//! What each tool the core runs does (rust/W8.md M1b, M1c): `catalog.ts`' `channelTool`s, as a
//! [`Spec`] over their channel, and the tools it builds by hand, as a [`Hand`] — every tool in the
//! catalogue but `eo_guide`, which [`super::tools`] answers from the catalogue itself.
//!
//! A renderer that `render.ts` writes is `desktop-mcphost-rs`'s gated port of it (`port::render_*`);
//! a sentence `catalog.ts` writes inline is written here, beside the tool it belongs to. A tool's
//! own schema (`ChannelToolSpec.input`, or the `safeParse` a hand-built `run` opens with) is
//! checked here in zod's words where it is the tool's alone ([`Input::Parsed`]); where it is its
//! channel's less some keys ([`Input::Without`]) the channel's own check is the tool's, as M1b left
//! a renamed tool's.

use std::collections::HashSet;
use std::rc::Rc;

use desktop_mcphost_rs::port;
use eo_js::Js;
use serde_json::{Map, Value, json};

use super::catalog::Audience;
use super::tools::{Hand, HandRun, Input, Outcome, Pending, Run, Spec, Stamping};
use crate::ported::{expected, js_trim};

/// How the core runs the tool EO calls `canonical`, or `None` for a name it does not know.
pub fn of(canonical: &str) -> Option<Run> {
    read_and_written(canonical)
        .or_else(|| channel_tool(canonical))
        .map(Run::Channel)
        .or_else(|| hand(canonical).map(Run::Hand))
}

// ── Over one channel ─────────────────────────────────────────────────

/// The `channelTool`s M1c took from the backend: the inline renders, the tools with an `input`
/// or a `forAgent` of their own, and the ones whose channel a host stamps.
#[allow(clippy::too_many_lines)]
fn channel_tool(canonical: &str) -> Option<Spec> {
    let spec = |channel, render, refusal| Some(Spec::new(channel, render, refusal));
    match canonical {
        // Filing and editing work, and saying something about it.
        "work_submit_plan" => spec(
            "work:submitPlan",
            |d, _| {
                let data = Js::of(d);
                if data.get("created")?.truthy() {
                    let keys = data.get("storyKeys")?;
                    say(format!(
                        "Created {} with {} storie(s): {}. They are on the pipeline now and will be picked up in dependency order.{}",
                        data.get("featureKey")?.to_js_string(),
                        keys.get("length")?.to_js_string(),
                        join(&keys, ", ")?,
                        warning_sentences(&data.get("warnings")?)?
                    ))
                } else {
                    say(format!(
                        "Nothing was created: {}",
                        or(&data.get("problem")?, "the plan was refused.")
                    ))
                }
            },
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("created")?.truthy() {
                    return Ok(None);
                }
                Ok(Some(format!(
                    "Nothing was created: {} Nothing has changed — fix the plan and send it again.",
                    or(&data.get("problem")?, "the plan was refused.")
                )))
            }),
        ),
        "work_submit_item" => spec(
            "work:submitItem",
            |d, _| {
                let data = Js::of(d);
                if data.get("created")?.truthy() {
                    say(format!(
                        "Created {}. It is on the pipeline now.{}",
                        data.get("key")?.to_js_string(),
                        warning_sentences(&data.get("warnings")?)?
                    ))
                } else {
                    say(format!(
                        "Nothing was created: {}",
                        or(&data.get("problem")?, "it was refused.")
                    ))
                }
            },
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("created")?.truthy() {
                    return Ok(None);
                }
                Ok(Some(format!(
                    "Nothing was created: {} Nothing has changed — fix it and send it again.",
                    or(&data.get("problem")?, "it was refused.")
                )))
            }),
        ),
        // Everything the channel takes but `delivery`, which is a person's choice (EO-176).
        "comment_post" => spec(
            "comments:post",
            |d, _| port::render_comment_posted(d.clone()),
            Some(|d, _| {
                if Js::of(d).get("commentId")?.is_null() {
                    port::render_comment_posted(d.clone()).map(|text| Some(words(&text)))
                } else {
                    Ok(None)
                }
            }),
        )
        .map(|spec| spec.input(Input::Without(&["delivery"]))),
        "item_update" => spec(
            "items:update",
            |d, _| text(port::render_item_updated(d.clone())),
            Some(|d, _| {
                let data = Js::of(d);
                let problem = data.get("problem")?;
                Ok((!problem.is_null())
                    .then(|| format!("{} Nothing has changed.", problem.to_js_string())))
            }),
        ),
        // EO's messages to the person (EO-918).
        "message_answer" => spec(
            "messages:answer",
            |d, _| port::render_message_handled(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        )
        .map(|spec| spec.input(Input::Parsed(check_message_answer))),
        "message_dismiss" => spec(
            "messages:dismiss",
            |d, _| port::render_message_handled(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        )
        .map(|spec| spec.input(Input::Parsed(check_message_dismiss))),
        // Reads with a shape of their own.
        "item_types_list" => spec(
            "itemTypes:list",
            |d, _| text(port::render_item_types(d.clone())),
            None,
        )
        .map(|spec| spec.input(Input::Parsed(check_item_types_list))),
        "worktrees_list" => spec(
            "worktrees:list",
            |d, _| text(port::render_worktrees(d.clone())),
            None,
        )
        .map(|spec| spec.input(Input::Parsed(check_worktrees_list))),
        "jobs_list" => spec(
            "jobs:list",
            |d, _| text(port::render_jobs(agent_jobs(d)?)),
            None,
        )
        .map(|spec| spec.for_agent(agent_jobs)),
        "job_get" => spec(
            "jobs:get",
            |d, _| text(port::render_job(agent_job_read(d)?)),
            None,
        )
        .map(|spec| spec.for_agent(agent_job_read)),
        "pipeline_export" => spec(
            "pipelines:export",
            |d, _| {
                let data = Js::of(d);
                let document = data.get("document")?;
                if document.is_nullish() {
                    say(format!(
                        "Nothing was exported: {}",
                        or(&data.get("problem")?, "it refused.")
                    ))
                } else {
                    Ok(document.to_value())
                }
            },
            None,
        )
        .map(|spec| spec.input(Input::Parsed(check_pipeline_export))),
        "pipeline_import_check" => spec("pipelines:importPreflight", render_import_check, None)
            .map(|spec| spec.input(Input::Parsed(check_pipeline_import_check))),
        "pipeline_import" => spec(
            "pipelines:import",
            |d, _| {
                let data = Js::of(d);
                if !data.get("imported")?.truthy() {
                    return say(format!(
                        "Nothing was imported: {}",
                        or(&data.get("problem")?, "it refused.")
                    ));
                }
                let modules = data.get("unapprovedModules")?;
                let unapproved = if is_zero(&modules.get("length")?) {
                    String::new()
                } else {
                    format!(
                        " {} module(s) arrived unapproved and must be read and approved before this pipeline will publish: {}.",
                        modules.get("length")?.to_js_string(),
                        join(&modules, ", ")?
                    )
                };
                let kept = core_schemas_actiondefinition_rs::port::kept_definitions_note(
                    data.get("keptDefinitions")?.to_value(),
                )?;
                say(format!(
                    "Imported as pipeline {}.{unapproved}{}",
                    data.get("pipelineId")?.to_js_string(),
                    if kept.is_empty() {
                        String::new()
                    } else {
                        format!(" {kept}")
                    }
                ))
            },
            Some(|d, _| {
                unless(
                    d,
                    "imported",
                    "Nothing was imported: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "jira_pull" => spec(
            "jira:pull",
            |d, _| {
                let data = Js::of(d);
                say(format!(
                    "Pulled {} comment(s), {} edit(s) and {} attachment(s).",
                    data.get("comments")?.to_js_string(),
                    data.get("edits")?.to_js_string(),
                    data.get("attachments")?.to_js_string()
                ))
            },
            None,
        ),
        // Agents and their actions.
        "agent_archive" => spec(
            "agents:archive",
            |_, _| {
                say(
                    "Agent archived. Nothing dispatches it now; the row is kept, so its runs and comments still resolve and agents_list still shows it.",
                )
            },
            Some(|d, tool| {
                if Js::of(d).get("archived")?.truthy() {
                    return Ok(None);
                }
                unconfirmed_agent_removal(d, "archived", tool).map(Some)
            }),
        ),
        "agent_delete" => spec(
            "agents:delete",
            |_, _| {
                say(
                    "Agent deleted. Nothing dispatches it now; its past runs and comments still show its name.",
                )
            },
            Some(|d, tool| {
                if Js::of(d).get("deleted")?.truthy() {
                    return Ok(None);
                }
                unconfirmed_agent_removal(d, "deleted", tool).map(Some)
            }),
        ),
        "role_action_save" => spec(
            "roleActions:save",
            render_role_action_saved,
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("saved")?.truthy() {
                    return Ok(None);
                }
                let problems = data.get("problems")?;
                let said = if is_zero(&problems.get("length")?) {
                    "it refused.".to_owned()
                } else {
                    join(&problems, " ")?
                };
                Ok(Some(format!(
                    "Nothing was saved: {said} Nothing has changed."
                )))
            }),
        ),
        "role_action_delete" => spec(
            "roleActions:delete",
            |_, _| say("Action definition deleted."),
            Some(|d, _| {
                unless(
                    d,
                    "deleted",
                    "Nothing was deleted: ",
                    " Nothing has changed.",
                )
            }),
        ),
        // Projects.
        "project_create" => spec(
            "projects:create",
            |d, _| text(port::render_project_written(d.clone(), "Created".into())),
            Some(|d, _| unless(d, "ok", "Nothing was created: ", " Nothing has changed.")),
        ),
        "project_update" => spec(
            "projects:update",
            |d, _| text(port::render_project_written(d.clone(), "Updated".into())),
            Some(|d, _| unless(d, "ok", "Nothing changed: ", "")),
        ),
        "project_add_repository" => spec(
            "projects:addProject",
            |d, _| text(port::render_project_written(d.clone(), "Added".into())),
            Some(|d, _| unless(d, "ok", "Nothing was added: ", "")),
        ),
        "project_remove_repository" => spec(
            "projects:removeProject",
            |d, _| text(port::render_project_written(d.clone(), "Removed".into())),
            Some(|d, _| unless(d, "ok", "Nothing was removed: ", " Nothing has changed.")),
        ),
        "project_archive" => spec(
            "projects:archive",
            render_project_archived,
            Some(project_not_archived),
        ),
        "project_restore" => spec(
            "projects:restore",
            |d, _| {
                let data = Js::of(d);
                say(format!(
                    "Restored \"{}\". {} unfinished ticket(s) are back in front of the scheduler.",
                    or(&data.get("name")?, "the project"),
                    data.get("unfinishedCount")?.to_js_string()
                ))
            },
            Some(|d, _| {
                unless(
                    d,
                    "restored",
                    "EO did not restore it: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "project_delete" => spec(
            "projects:delete",
            render_project_deleted,
            Some(project_not_deleted),
        ),
        // Jira.
        "jira_save_status_map" => spec(
            "jira:saveStatusMap",
            |_, _| {
                say(
                    "Status map saved. It is the whole map now — repositories_list reports it, and a step missing from it moves nothing in Jira.",
                )
            },
            Some(|d, _| unless_or(d, "ok", "Nothing changed: ", "EO refused.", "")),
        ),
        "jira_save_transition_fields" => spec(
            "jira:saveTransitionFields",
            |_, _| say("Transition fields saved. Every later move into that status sends them."),
            Some(|d, _| {
                unless_or(
                    d,
                    "ok",
                    "Nothing changed: ",
                    "EO refused.",
                    " EO records what a transition needs the first time Jira refuses one, so a status nothing has been pushed into yet has nothing to fill in.",
                )
            }),
        ),
        "jira_disconnect" => spec(
            "jira:disconnect",
            |d, _| {
                say(if Js::of(d).get("ok")?.truthy() {
                    "Disconnected. The repository mirrors nowhere: its project key, extra fields and status map are gone, and the site's token with them if nothing else was using it."
                } else {
                    "Nothing changed."
                })
            },
            Some(|d, _| {
                Ok((!Js::of(d).get("ok")?.truthy()).then(|| {
                    "Nothing changed: EO has no repository with that id. Call repositories_list for the ones it has.".to_owned()
                }))
            }),
        ),
        "jira_connection_save" => spec(
            "jiraConnections:save",
            render_jira_connection_saved,
            Some(|d, _| {
                unless(
                    d,
                    "ok",
                    "Nothing was saved: ",
                    " EO proves a token before storing it, so nothing has changed.",
                )
            }),
        ),
        "jira_connection_remove" => spec(
            "jiraConnections:remove",
            |d, _| {
                either(
                    d,
                    "ok",
                    "Site forgotten, and its stored token with it.",
                    "Nothing was removed: ",
                )
            },
            Some(|d, _| unless(d, "ok", "Nothing was removed: ", " Nothing has changed.")),
        ),
        "jira_connect" => spec(
            "jira:connect",
            |d, _| {
                either(
                    d,
                    "ok",
                    "Repository connected to Jira. jira_save_status_map is what makes its tickets move issues.",
                    "Not connected: ",
                )
            },
            Some(|d, _| unless(d, "ok", "Not connected: ", " Nothing has changed.")),
        ),
        // The catalogues.
        "mcp_server_archive" => spec(
            "mcpServers:archive",
            |_, _| {
                say(
                    "MCP server archived. Nothing is dispatched with it now; the row is kept, so mcp_servers_list with includeArchived still shows it.",
                )
            },
            Some(|d, _| {
                unless(
                    d,
                    "archived",
                    "Nothing was archived: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "mcp_server_set_secret" => spec(
            "mcpServers:setSecret",
            |d, _| {
                either(
                    d,
                    "saved",
                    "Value stored in the OS keychain. Nothing reads it back out — mcp_servers_list will say the name is set and never what is behind it.",
                    "Nothing was stored: ",
                )
            },
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("saved")?.truthy() {
                    return Ok(None);
                }
                let problem = or(&data.get("problem")?, "it refused.");
                let warning = data.get("keychain")?.get("warning")?.to_value();
                let keychain = if warning.is_null() || warning == Value::String(problem.clone()) {
                    String::new()
                } else {
                    format!(" {}", words(&warning))
                };
                Ok(Some(format!(
                    "Nothing was stored: {problem}{keychain} Nothing has changed."
                )))
            }),
        ),
        "mcp_server_clear_secret" => spec(
            "mcpServers:clearSecret",
            |d, _| {
                say(if Js::of(d).get("cleared")?.truthy() {
                    "EO holds no value for that variable now. Any agent that server is attached to is dispatched without it, from the next dispatch on."
                } else {
                    "There was no such value."
                })
            },
            None,
        ),
        "skill_save" => spec(
            "skills:save",
            |d, _| text(port::render_skill_saved(d.clone())),
            Some(|d, _| unless(d, "saved", "Nothing was saved: ", " Nothing has changed.")),
        ),
        "skill_set_enabled" => spec(
            "skills:setEnabled",
            |d, _| text(port::render_skill_switched(d.clone())),
            Some(|d, _| {
                when_null(
                    d,
                    "skill",
                    "Nothing was switched: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "skill_archive" => spec(
            "skills:archive",
            |_, _| {
                say(
                    "Skill archived. It is delivered to nobody now; the row is kept, so skills_list with includeArchived still shows it, and skill_restore_version brings it back.",
                )
            },
            Some(|d, _| {
                unless(
                    d,
                    "archived",
                    "Nothing was archived: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "skill_restore_version" => spec(
            "skills:restoreVersion",
            |d, _| text(port::render_skill_restored(d.clone())),
            Some(|d, _| {
                when_null(
                    d,
                    "skill",
                    "Nothing was restored: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "cli_tool_archive" => spec(
            "cliTools:archive",
            |_, _| {
                say(
                    "Command-line tool archived. No agent is told about it now; the row is kept, so cli_tools_list with includeArchived still shows it.",
                )
            },
            Some(|d, _| {
                unless(
                    d,
                    "archived",
                    "Nothing was archived: ",
                    " Nothing has changed.",
                )
            }),
        ),
        // Modules.
        "module_save" => spec(
            "modules:save",
            render_module_saved,
            Some(|d, _| unless(d, "saved", "Nothing was saved: ", " Nothing has changed.")),
        ),
        "module_test_save" => spec(
            "moduleTests:save",
            render_module_test_saved,
            Some(|d, _| unless(d, "saved", "Nothing was saved: ", " Nothing has changed.")),
        ),
        "module_test_delete" => spec(
            "moduleTests:delete",
            |d, _| {
                let withdrawn = Js::of(d).get("approvalWithdrawn")?.truthy();
                say(format!(
                    "Test case deleted. The module's tests are re-running without it.{}",
                    port::approval_withdrawn_note(withdrawn)?
                ))
            },
            Some(|d, _| unless(d, "deleted", "Nothing was deleted: ", "")),
        ),
        "module_tests_run" => spec(
            "moduleTests:run",
            |d, _| {
                let data = Js::of(d);
                let run = data.get("run")?;
                if run.is_null() {
                    say(format!(
                        "The tests did not run: {}",
                        or(&data.get("problem")?, "it refused.")
                    ))
                } else {
                    text(port::render_module_test_run(run.to_value()))
                }
            },
            Some(|d, _| when_null(d, "run", "The tests did not run: ", "")),
        ),
        "module_approve" => spec(
            "modules:approve",
            render_module_approved,
            Some(module_not_approved),
        ),
        "module_version_restore" => spec(
            "moduleVersions:restore",
            render_module_restored,
            Some(|d, _| {
                unless(
                    d,
                    "restored",
                    "Nothing was restored: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "module_archive" => spec(
            "modules:archive",
            |_, _| say("Module archived."),
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("archived")?.truthy() {
                    return Ok(None);
                }
                Ok(Some(format!(
                    "EO did not archive it: {} pipeline step(s) still use it. Take it off those steps first. Nothing has changed.",
                    data.get("usedByStepCount")?.to_js_string()
                )))
            }),
        ),
        "module_secrets_list" => spec("moduleSecrets:list", render_module_secrets, None),
        "module_secret_set" => spec(
            "moduleSecrets:set",
            |d, _| {
                let data = Js::of(d);
                if !data.get("saved")?.truthy() {
                    return say(format!(
                        "Not stored: {}",
                        or(&data.get("problem")?, "it refused.")
                    ));
                }
                let replaced = data.get("replaced")?;
                say(if replaced.is_str("value") {
                    "Reference set. It replaced a stored value for this name in the same scope, and that value is gone for good."
                } else if replaced.is_str("reference") {
                    "Secret stored in the OS keychain. It replaced a reference to EO's environment for this name in the same scope."
                } else {
                    "Saved."
                })
            },
            Some(|d, _| unless(d, "saved", "Not stored: ", " Nothing has changed.")),
        ),
        "module_secret_clear" => spec(
            "moduleSecrets:clear",
            |d, _| {
                say(if Js::of(d).get("cleared")?.truthy() {
                    "Secret removed."
                } else {
                    "There was no such secret."
                })
            },
            None,
        ),
        "environment_variables_list" => spec(
            "environmentVariables:list",
            render_environment_variables,
            None,
        )
        .map(|spec| spec.for_agent(environment_variables_for_agent)),
        "environment_variable_set" => spec(
            "environmentVariables:set",
            |d, _| either(d, "saved", "Environment variable saved.", "Not saved: "),
            Some(|d, _| unless(d, "saved", "Not saved: ", " Nothing has changed.")),
        ),
        "environment_variable_clear" => spec(
            "environmentVariables:clear",
            |d, _| {
                say(if Js::of(d).get("cleared")?.truthy() {
                    "Environment variable removed."
                } else {
                    "That is not an environment variable name."
                })
            },
            None,
        ),
        // Deletes.
        "comment_delete" => spec(
            "comments:delete",
            |d, _| {
                let data = Js::of(d);
                if data.get("deleted")?.truthy() {
                    say(format!(
                        "Deleted {} comment(s).",
                        data.get("deletedCount")?.to_js_string()
                    ))
                } else {
                    say(format!(
                        "Nothing was deleted: {}",
                        or(&data.get("problem")?, "it refused.")
                    ))
                }
            },
            Some(|d, _| {
                unless(
                    d,
                    "deleted",
                    "EO did not delete it: ",
                    " Nothing has changed.",
                )
            }),
        ),
        "attachment_delete" => spec(
            "attachments:delete",
            |d, _| {
                say(if Js::of(d).get("deleted")?.truthy() {
                    "Attachment deleted: the row and the file are gone from EO. If it was mirrored to Jira, deleting it there is queued and happens when the outbox next drains — until then the issue still has its copy."
                } else {
                    "Nothing was deleted."
                })
            },
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("deleted")?.truthy() {
                    return Ok(None);
                }
                let problem = data.get("problem")?;
                Ok(Some(if problem.is_null() {
                    "Nothing was deleted: EO has no attachment with that id. Read the ids off ticket_get rather than constructing one. Nothing has changed.".to_owned()
                } else {
                    format!(
                        "Nothing was deleted: {} Nothing has changed.",
                        problem.to_js_string()
                    )
                }))
            }),
        ),
        "pipeline_delete" => spec(
            "pipelines:delete",
            |d, _| {
                say(format!(
                    "Pipeline archived, and {} ticket(s) with it.",
                    Js::of(d).get("archivedItemCount")?.to_js_string()
                ))
            },
            Some(|d, tool| {
                let data = Js::of(d);
                if data.get("deleted")?.truthy() {
                    return Ok(None);
                }
                let blocked = data.get("blockedByActiveRun")?.truthy();
                Ok(Some(
                    active_run_refusal("archive", tool, blocked)?.unwrap_or_else(|| {
                        "EO did not archive it. Nothing has changed.".to_owned()
                    }),
                ))
            }),
        ),
        // Runtimes, repositories, workspaces and worktrees.
        "runtime_install" => spec(
            "runtime:install",
            |d, _| either(d, "ok", "Runtime installed.", "Not installed: "),
            Some(|d, _| unless(d, "ok", "Not installed: ", " Nothing has changed.")),
        ),
        "runtime_set_automatic_updates" => spec(
            "runtime:setAutomaticUpdates",
            |d, _| {
                either(
                    d,
                    "ok",
                    "Automatic updates setting applied.",
                    "The setting was written, but reconciling the runtime failed: ",
                )
            },
            None,
        ),
        "runtime_remove" => spec(
            "runtime:remove",
            |d, _| either(d, "ok", "Runtime removed.", "Not removed: "),
            Some(|d, _| unless(d, "ok", "Not removed: ", " Nothing has changed.")),
        ),
        "runtime_set_enabled" => spec(
            "runtime:setEnabled",
            |d, _| either(d, "ok", "Runtime setting applied.", "Not applied: "),
            Some(|d, _| unless(d, "ok", "Not applied: ", " Nothing has changed.")),
        ),
        "repository_remove" => spec(
            "repositories:remove",
            |d, _| either(d, "ok", "Repository detached.", "Not detached: "),
            Some(|d, _| unless(d, "ok", "Not detached: ", " Nothing has changed.")),
        ),
        "workspace_remove" => spec(
            "workspaces:remove",
            |d, _| {
                either(
                    d,
                    "ok",
                    "Workspace detached. Nothing on disk was touched.",
                    "Not detached: ",
                )
            },
            Some(|d, _| unless(d, "ok", "Not detached: ", " Nothing has changed.")),
        ),
        "worktree_release" => spec(
            "worktrees:release",
            |d, _| {
                let data = Js::of(d);
                if data.get("released")?.truthy() {
                    say("Worktree released. Its branch is untouched.")
                } else {
                    say(format!(
                        "Not released: {}",
                        or(&data.get("reason")?, "it refused.")
                    ))
                }
            },
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("released")?.truthy() {
                    return Ok(None);
                }
                Ok(Some(format!(
                    "Not released: {} Nothing has changed.",
                    or(&data.get("reason")?, "it refused.")
                )))
            }),
        ),
        _ => None,
    }
}

// ── Sentences ────────────────────────────────────────────────────────

/// A sentence as the text.
#[expect(clippy::unnecessary_wraps, reason = "a renderer's shape")]
fn say(text: impl Into<String>) -> Result<Value, String> {
    Ok(Value::String(text.into()))
}

/// `${value ?? fallback}`.
fn or(value: &Js<'_>, fallback: &str) -> String {
    if value.is_nullish() {
        fallback.to_owned()
    } else {
        value.to_js_string()
    }
}

/// `String(value)`.
fn words(value: &Value) -> String {
    Js::of(value).to_js_string()
}

/// `x === 0`, for a length.
fn is_zero(value: &Js<'_>) -> bool {
    value.to_value() == json!(0)
}

/// `array.join(separator)`, each entry as `String` writes it (null and undefined as "").
fn join(array: &Js<'_>, separator: &str) -> Result<String, String> {
    Ok(array
        .array_for("join", "array")?
        .iter()
        .map(|entry| {
            if entry.is_null() {
                String::new()
            } else {
                words(entry)
            }
        })
        .collect::<Vec<_>>()
        .join(separator))
}

/// `warningSentences(warnings)`: ` Warning: …` for each.
fn warning_sentences(warnings: &Js<'_>) -> Result<String, String> {
    if warnings.is_nullish() {
        return Ok(String::new());
    }
    Ok(warnings
        .array_for("map", "warnings")?
        .iter()
        .map(|warning| format!(" Warning: {}", words(warning)))
        .collect())
}

/// `data[flag] ? yes : `${no}${data.problem ?? "it refused."}``.
fn either(data: &Value, flag: &str, yes: &str, no: &str) -> Result<Value, String> {
    let shown = Js::of(data);
    if shown.get(flag)?.truthy() {
        return say(yes);
    }
    say(format!("{no}{}", or(&shown.get("problem")?, "it refused.")))
}

/// `data[key] === null ? `${before}${data.problem ?? "it refused."}${after}` : null`.
fn when_null(data: &Value, key: &str, before: &str, after: &str) -> Result<Option<String>, String> {
    if !Js::of(data).get(key)?.is_null() {
        return Ok(None);
    }
    problem_sentence(data, before, after)
}

/// `data[flag] ? null : `${before}${data.problem ?? fallback}${after}``.
fn unless_or(
    data: &Value,
    flag: &str,
    before: &str,
    fallback: &str,
    after: &str,
) -> Result<Option<String>, String> {
    let shown = Js::of(data);
    if shown.get(flag)?.truthy() {
        return Ok(None);
    }
    Ok(Some(format!(
        "{before}{}{after}",
        or(&shown.get("problem")?, fallback)
    )))
}

/// `unconfirmedAgentRemoval(data, verb, tool)`.
fn unconfirmed_agent_removal(data: &Value, verb: &str, tool: &str) -> Result<String, String> {
    let shown = Js::of(data);
    let problem = shown.get("problem")?;
    let impact = shown.get("impact")?;
    if !problem.is_null() || impact.is_null() {
        return Ok(format!(
            "Nothing was {verb}: {} Nothing has changed.",
            or(&problem, "it refused.")
        ));
    }
    let affected = port::describe_agent_removal(impact.to_value())?;
    let affected = if affected.is_empty() {
        String::new()
    } else {
        format!(" {affected}")
    };
    Ok(format!(
        "Nothing has been {verb} yet.{affected} Tell the person, and call {tool} again with confirm: true only once they have said to go ahead."
    ))
}

/// An array's entries, or none.
fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// `render.ts`' `stamp(ms)`.
fn stamp(ms: &Js<'_>) -> String {
    let Some(ms) = ms.to_value().as_f64() else {
        return "unknown".to_owned();
    };
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return "unknown".to_owned();
    }
    let iso = crate::core::memory::js::iso_string(ms);
    format!("{}Z", iso.get(..19).unwrap_or(&iso))
}

/// `n.toLocaleString("en-US")`, for a count.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `entries.map((entry) => entry.itemKey).join(", ")`.
fn item_keys(entries: &Js<'_>) -> Result<String, String> {
    Ok(entries
        .array_for("map", "running")?
        .iter()
        .map(|entry| words(&entry["itemKey"]))
        .collect::<Vec<_>>()
        .join(", "))
}

// ── Inline renders ───────────────────────────────────────────────────

/// `role_action_save`'s `render`.
fn render_role_action_saved(d: &Value, input: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let learning = data.get("learningReview")?;
    let review = if learning.is_undefined() {
        ""
    } else if learning.truthy() {
        " Each run of it is followed by a learning review."
    } else {
        " Its runs get no learning review."
    };
    let request = Js::of(input);
    if request.get("results")?.is_undefined() {
        if !data.get("saved")?.truthy() {
            return say("Nothing was saved.");
        }
        let role = request.get("role")?.to_js_string();
        return say(format!(
            "Saved the {} role's \"{}\" learning review setting; nothing else about the action changed.{review}",
            js_trim(&role),
            request.get("action")?.to_js_string()
        ));
    }
    let definition = data.get("definition")?;
    if definition.is_null() {
        return say("Nothing was saved.");
    }
    let keys: Vec<String> = definition
        .get("results")?
        .array_for("map", "results")?
        .iter()
        .map(|result| words(&result["key"]))
        .collect();
    say(format!(
        "Saved the {} role's \"{}\" action. It can return: {}. Every step that uses it must route each of those keys.{review}",
        definition.get("role")?.to_js_string(),
        definition.get("action")?.to_js_string(),
        keys.join(", ")
    ))
}

/// `project_archive`'s `render`.
fn render_project_archived(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let running = data.get("running")?;
    let stopped = if is_zero(&running.get("length")?) {
        String::new()
    } else {
        format!(" Stopped the agent on {}.", item_keys(&running)?)
    };
    let active = data.get("activeProjectId")?;
    let showing = if active.is_null() {
        "no project".to_owned()
    } else {
        format!("project {}", active.to_js_string())
    };
    say(format!(
        "Archived \"{}\". {} unfinished ticket(s) are paused until it is restored.{stopped} The app window is showing {showing}.",
        or(&data.get("name")?, "the project"),
        data.get("unfinishedCount")?.to_js_string()
    ))
}

/// `project_archive`'s `refusal`.
fn project_not_archived(d: &Value, tool: &str) -> Result<Option<String>, String> {
    let data = Js::of(d);
    if data.get("archived")?.truthy() {
        return Ok(None);
    }
    let problem = data.get("problem")?;
    if !problem.is_null() {
        return Ok(Some(format!(
            "EO did not archive it: {} Nothing has changed.",
            problem.to_js_string()
        )));
    }
    let running = data.get("running")?;
    let running = if is_zero(&running.get("length")?) {
        String::new()
    } else {
        format!(
            " An agent is running on {}; archiving stops it.",
            item_keys(&running)?
        )
    };
    Ok(Some(format!(
        "Nothing has been archived yet. \"{}\" has {} unfinished ticket(s), and every one of them pauses until it is restored.{running} Call {tool} again with confirm: true only once the person has said to archive it.",
        or(&data.get("name")?, "This project"),
        data.get("unfinishedCount")?.to_js_string()
    )))
}

/// `project_delete`'s `render`.
fn render_project_deleted(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let leftover = data.get("leftoverWorktrees")?;
    let leftover = if is_zero(&leftover.get("length")?) {
        String::new()
    } else {
        let entries: Vec<String> = leftover
            .array_for("map", "leftoverWorktrees")?
            .iter()
            .map(|entry| format!("{} ({})", words(&entry["path"]), words(&entry["problem"])))
            .collect();
        format!(" Still on disk: {}", entries.join("; "))
    };
    say(format!(
        "Deleted \"{}\" and {} ticket(s).{leftover}",
        or(&data.get("name")?, "the project"),
        data.get("deletedCount")?.to_js_string()
    ))
}

/// `project_delete`'s `refusal`.
fn project_not_deleted(d: &Value, tool: &str) -> Result<Option<String>, String> {
    let data = Js::of(d);
    if data.get("deleted")?.truthy() {
        return Ok(None);
    }
    let problem = data.get("problem")?;
    if !problem.is_null() {
        return Ok(Some(format!(
            "EO did not delete it: {} Nothing has changed.",
            problem.to_js_string()
        )));
    }
    let running = data.get("running")?;
    let running = if is_zero(&running.get("length")?) {
        String::new()
    } else {
        format!(
            " An agent is running on {}; deleting stops it.",
            item_keys(&running)?
        )
    };
    let uncommitted = data.get("uncommitted")?;
    let dirty = if is_zero(&uncommitted.get("length")?) {
        String::new()
    } else {
        let entries: Vec<String> = uncommitted
            .array_for("map", "uncommitted")?
            .iter()
            .map(|entry| {
                format!(
                    "{} ({})",
                    words(&entry["itemKey"]),
                    words(&entry["changes"])
                )
            })
            .collect();
        format!(
            " Uncommitted changes in the worktree of {} would be lost; their branches are kept.",
            entries.join(", ")
        )
    };
    Ok(Some(format!(
        "Nothing has been deleted yet. \"{}\" has {} unfinished ticket(s) of {}, and every one of them goes with its history.{running}{dirty} Call {tool} again with confirm: true only once the person has said to delete it.",
        or(&data.get("name")?, "This project"),
        data.get("unfinishedCount")?.to_js_string(),
        data.get("itemCount")?.to_js_string()
    )))
}

/// `jira_connection_save`'s `render`.
fn render_jira_connection_saved(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    if !data.get("ok")?.truthy() {
        return say(format!(
            "Nothing was saved: {}",
            or(&data.get("problem")?, "it refused.")
        ));
    }
    let site = data.get("connection")?;
    let named = if site.is_undefined() {
        "The site".to_owned()
    } else {
        let name = site.get("name")?.to_js_string();
        let shown = if js_trim(&name).is_empty() {
            site.get("baseUrl")?.to_js_string()
        } else {
            js_trim(&name).to_owned()
        };
        format!("{shown} (id: {})", site.get("id")?.to_js_string())
    };
    let where_ = if site.is_undefined() {
        " — jira_connections_list has its id"
    } else {
        ""
    };
    say(format!(
        "{named} is saved, and its token is stored on this machine where nothing can read it back. jira_connect points a repository at it{where_}."
    ))
}

/// `module_save`'s `render`.
fn render_module_saved(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let module = data.get("module")?;
    if !data.get("saved")?.truthy() || module.is_null() {
        return say(format!(
            "Nothing was saved: {}",
            or(&data.get("problem")?, "it refused.")
        ));
    }
    let tests = module.get("testCount")?;
    let cases = if is_zero(&tests) {
        " It has no test cases yet, and cannot be approved until it has at least one.".to_owned()
    } else {
        format!(
            " It has {} test case(s); they are re-running in the background.",
            tests.to_js_string()
        )
    };
    let approval = if data.get("approvalWithdrawn")?.truthy() {
        "This save withdrew its approval, so steps that run it stop and no pipeline naming it will publish until a person approves it again with module_approve, which runs every test case."
    } else if !module.get("approvedAt")?.is_null() {
        "It is still approved: its code, manifest and test cases are the ones that were approved."
    } else {
        "It is not approved, so no pipeline naming it will publish until a person has read the code and approved it."
    };
    say(format!(
        "Saved \"{}\" (slug: {}, id: {}). {approval}{cases}{}",
        module.get("name")?.to_js_string(),
        module.get("slug")?.to_js_string(),
        module.get("id")?.to_js_string(),
        port::render_machine_specific(module.get("machineSpecific")?.to_value(), None)?
    ))
}

/// `module_test_save`'s `render`.
fn render_module_test_saved(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let test = data.get("test")?;
    if !data.get("saved")?.truthy() || test.is_null() {
        return say(format!(
            "Nothing was saved: {}",
            or(&data.get("problem")?, "it refused.")
        ));
    }
    let warnings = port::machine_specific::test_case_machine_specific_warnings(test.to_value())?;
    say(format!(
        "Saved the test case \"{}\" (id: {}). The module's tests are re-running in the background; module_tests_run waits for a result.{}{}",
        test.get("description")?.to_js_string(),
        test.get("id")?.to_js_string(),
        port::approval_withdrawn_note(data.get("approvalWithdrawn")?.truthy())?,
        port::render_machine_specific(warnings, None)?
    ))
}

/// `MODULE_COVERAGE_BAR`.
const MODULE_COVERAGE_BAR: u32 = 80;

/// `module_approve`'s `render`.
fn render_module_approved(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    if !data.get("approved")?.truthy() {
        return say(format!(
            "Not approved: {}",
            or(&data.get("problem")?, "it refused.")
        ));
    }
    say(format!(
        "Module approved. Every test case passed; line coverage {}%.{}",
        or(&data.get("lineCoverage")?, "0"),
        port::render_machine_specific(data.get("machineSpecific")?.to_value(), None)?
    ))
}

/// `module_approve`'s `refusal`.
fn module_not_approved(d: &Value, tool: &str) -> Result<Option<String>, String> {
    let data = Js::of(d);
    if data.get("approved")?.truthy() {
        return Ok(None);
    }
    if data.get("coverageAcknowledgementNeeded")?.truthy() {
        return Ok(Some(format!(
            "Not approved: every test case passed, but line coverage is {}% — under the {MODULE_COVERAGE_BAR}% bar. Tell the person that figure; call {tool} again with acknowledgeLowCoverage: true only if they say to approve it anyway. Nothing has changed.",
            or(&data.get("lineCoverage")?, "0")
        )));
    }
    Ok(Some(format!(
        "Not approved: {} Nothing has changed.",
        or(&data.get("problem")?, "it refused.")
    )))
}

/// `module_version_restore`'s `render`.
fn render_module_restored(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let module = data.get("module")?;
    if !data.get("restored")?.truthy() || module.is_null() {
        return say(format!(
            "Nothing was restored: {}",
            or(&data.get("problem")?, "it refused.")
        ));
    }
    let approval = if module.get("approvedAt")?.is_null() {
        "**not approved** — it needs approving before a pipeline naming it will publish"
    } else {
        "approved, because a person approved exactly this code and these test cases before"
    };
    say(format!(
        "Restored \"{}\" as v{}. It is {approval}. It has {} test case(s); they are re-running in the background.",
        module.get("name")?.to_js_string(),
        or(&data.get("version")?, "?"),
        module.get("testCount")?.to_js_string()
    ))
}

/// `module_secrets_list`'s `render`.
fn render_module_secrets(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let names = data.get("names")?;
    let shared = if is_zero(&names.get("length")?) {
        "none".to_owned()
    } else {
        join(&names, ", ")?
    };
    let overrides = data.get("overrides")?;
    let overrides = if is_zero(&overrides.get("length")?) {
        "none".to_owned()
    } else {
        join(&overrides, ", ")?
    };
    let references = data.get("references")?;
    let references = if is_zero(&references.get("length")?) {
        "none".to_owned()
    } else {
        references
            .array_for("map", "references")?
            .iter()
            .map(|reference| {
                let scope = if reference["scope"] == "step" {
                    "(this step)"
                } else {
                    "(shared)"
                };
                let available = if Js::of(&reference["available"]).truthy() {
                    "EO's environment has it"
                } else {
                    "missing or empty in EO's environment, so a step needing it will be refused"
                };
                format!(
                    "\n- {} {scope} reads {} — {available}",
                    words(&reference["name"]),
                    words(&reference["variable"])
                )
            })
            .collect()
    };
    say(format!(
        "Shared: {shared}\nOverriding for this step: {overrides}\nReferences to EO's environment: {references}"
    ))
}

/// `environment_variables_list`'s `render`.
fn render_environment_variables(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let variables = data.get("variables")?;
    if is_zero(&variables.get("length")?) {
        return say("No environment variables are set.");
    }
    say(variables
        .array_for("map", "variables")?
        .iter()
        .map(|variable| {
            if variable["scope"] == "step" {
                format!(
                    "- {} (this step) — set; a step's own value is not shown to agents",
                    words(&variable["name"])
                )
            } else {
                format!(
                    "- {}={} (shared)",
                    words(&variable["name"]),
                    words(&variable["value"])
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// `environment_variables_list`'s `forAgent`: a step's own value is not the agent's to read.
fn environment_variables_for_agent(d: &Value) -> Result<Value, String> {
    let variables: Vec<Value> = Js::of(d)
        .get("variables")?
        .array_for("map", "variables")?
        .iter()
        .map(|variable| {
            if variable["scope"] == "step" {
                json!({ "name": variable["name"], "value": null, "scope": "step" })
            } else {
                variable.clone()
            }
        })
        .collect();
    Ok(json!({ "variables": variables }))
}

/// `jobs_list`' `render` and `forAgent`: each job as an agent reads it.
fn agent_jobs(d: &Value) -> Result<Value, String> {
    let mut jobs = Vec::new();
    for job in Js::of(d).get("jobs")?.array_for("map", "jobs")? {
        jobs.push(port::agent_job(job.clone())?);
    }
    Ok(json!({ "jobs": jobs }))
}

/// `job_get`'s `render` and `forAgent`.
fn agent_job_read(d: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let job = data.get("job")?;
    let job = if job.is_null() {
        Value::Null
    } else {
        port::agent_job(job.to_value())?
    };
    let mut out = Map::new();
    out.insert("job".into(), job);
    for key in ["occurrences", "checks"] {
        let value = data.get(key)?;
        if !value.is_undefined() {
            out.insert(key.into(), value.to_value());
        }
    }
    Ok(Value::Object(out))
}

/// `pipeline_import_check`'s `render`.
#[expect(clippy::too_many_lines, reason = "one render, as catalog.ts writes it")]
fn render_import_check(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let problem = data.get("problem")?;
    if !problem.is_null() {
        return say(format!(
            "That document cannot be imported: {}",
            problem.to_js_string()
        ));
    }
    let p = data.get("preflight")?;
    if p.is_null() {
        return say("Nothing to check.");
    }
    let entries = |key: &str| -> Result<Vec<Value>, String> {
        Ok(p.get(key)?.array_for("map", key)?.to_vec())
    };
    let wanted = |item: &Value| -> Result<String, String> {
        Ok(format!(
            "- {} (wanted by {})",
            words(&item["name"]),
            join(&Js::of(&item["wantedBy"]), ", ")?
        ))
    };
    let mut lines = vec![
        format!(
            "Importing \"{}\" would bring {} module(s).",
            p.get("pipelineName")?.to_js_string(),
            p.get("moduleCount")?.to_js_string()
        ),
        String::new(),
    ];
    let binaries = entries("missingBinaries")?;
    if !binaries.is_empty() {
        lines.push("Missing binaries:".into());
        for item in &binaries {
            lines.push(wanted(item)?);
        }
        lines.push(String::new());
    }
    let secrets = entries("missingSecrets")?;
    if !secrets.is_empty() {
        lines.push("Secrets not set here:".into());
        for item in &secrets {
            lines.push(wanted(item)?);
        }
        lines.push(String::new());
    }
    let network = p.get("wantsNetwork")?;
    if !is_zero(&network.get("length")?) {
        lines.push(format!(
            "Modules that reach the network: {}",
            join(&network, ", ")?
        ));
        lines.push(String::new());
    }
    let collisions = entries("collisions")?;
    if !collisions.is_empty() {
        lines.push("Slug collisions — each has to be decided in pipeline_import:".into());
        for item in &collisions {
            lines.push(format!(
                "- {}: yours \"{}\" vs theirs \"{}\"",
                words(&item["slug"]),
                words(&item["localName"]),
                words(&item["incomingName"])
            ));
        }
        lines.push(String::new());
    }
    let refusal = p.get("refusal")?;
    if !refusal.is_null() {
        lines.push(refusal.to_js_string());
        lines.push(String::new());
    }
    let capabilities = entries("capabilities")?;
    if !capabilities.is_empty() {
        lines.push("What this pack can reach:".into());
        for item in &capabilities {
            lines.push(format!(
                "- {}: {}",
                words(&item["server"]),
                words(&item["line"])
            ));
        }
        lines.push(String::new());
    }
    let item_types = entries("itemTypes")?;
    if !item_types.is_empty() {
        let labels: Vec<String> = item_types
            .iter()
            .map(|item| {
                let kept = if Js::of(&item["present"]).truthy() {
                    " (already here, kept as it is)"
                } else {
                    ""
                };
                format!("{}{kept}", words(&item["label"]))
            })
            .collect();
        lines.push(format!("Item types: {}", labels.join(", ")));
        lines.push(String::new());
    }
    for item in &item_types {
        if !item["conflict"].is_null() {
            lines.push(words(&item["conflict"]));
            lines.push(String::new());
        }
    }
    let slots = entries("roleSlots")?;
    if !slots.is_empty() {
        lines.push("Roles:".into());
        for slot in &slots {
            let recommendation = if slot["recommendedBackend"].is_null() {
                "no backend recommended".to_owned()
            } else {
                let model = if slot["recommendedModel"].is_null() {
                    String::new()
                } else {
                    format!(" ({})", words(&slot["recommendedModel"]))
                };
                let signed_out = if slot["backendSignedIn"] == Value::Bool(false) {
                    ", not signed in here"
                } else {
                    ""
                };
                format!(
                    "built on {}{model}{signed_out}",
                    words(&slot["recommendedBackend"])
                )
            };
            lines.push(format!(
                "- {}: {}, {recommendation}",
                words(&slot["slug"]),
                words(&port::kind_binding_line(slot.clone())?)
            ));
        }
        lines.push(String::new());
    }
    let connectors = entries("connectors")?;
    if !connectors.is_empty() {
        lines.push("Connectors (they land disconnected):".into());
        for item in &connectors {
            let connected = if Js::of(&item["connected"]).truthy() {
                " — connected here"
            } else {
                " — not connected here"
            };
            lines.push(format!("- {}{connected}", words(&item["label"])));
        }
        lines.push(String::new());
    }
    let machine = entries("machineSpecific")?;
    if !machine.is_empty() {
        lines.push("These look like they only hold on the machine the document was written on, and may not work here. This is advice — the import is not refused or changed because of it:".into());
        for entry in &machine {
            for warning in Js::of(&entry["warnings"]).array_for("flatMap", "warnings")? {
                lines.push(format!(
                    "- {}, {}",
                    words(&entry["where"]),
                    port::machine_specific::describe_machine_specific_warning(warning.clone())?
                ));
            }
        }
        lines.push(String::new());
    }
    if binaries.is_empty() && secrets.is_empty() && collisions.is_empty() {
        lines.push("Nothing is missing and nothing collides.".into());
    }
    say(lines.join("\n"))
}

// ── zod, in its own words ────────────────────────────────────────────

/// A tool's own schema, checked as zod checks it: its issues by message alone, or with their path
/// joined in front (`path.join(".") + ": "`) where the tool says which field.
struct Zod {
    paths: bool,
    issues: Vec<String>,
}

impl Zod {
    fn messages() -> Self {
        Self {
            paths: false,
            issues: Vec::new(),
        }
    }

    fn paths() -> Self {
        Self {
            paths: true,
            issues: Vec::new(),
        }
    }

    fn issue(&mut self, path: &[&str], message: impl Into<String>) {
        let message = message.into();
        if self.paths && !path.is_empty() {
            self.issues.push(format!("{}: {message}", path.join(".")));
        } else {
            self.issues.push(message);
        }
    }

    /// The fields of the object at the top, or its one issue.
    fn object<'v>(&mut self, value: &'v Value) -> Option<&'v Map<String, Value>> {
        self.object_at(Some(value), &[])
    }

    fn object_at<'v>(
        &mut self,
        value: Option<&'v Value>,
        path: &[&str],
    ) -> Option<&'v Map<String, Value>> {
        if let Some(Value::Object(fields)) = value {
            return Some(fields);
        }
        self.issue(path, expected("object", value));
        None
    }

    /// `z.string()`, with `.min(min)` and `.max(max)` in UTF-16 units: every check reported.
    fn string(
        &mut self,
        value: Option<&Value>,
        path: &[&str],
        min: Option<usize>,
        max: Option<usize>,
    ) -> Option<Value> {
        let Some(Value::String(text)) = value else {
            self.issue(path, expected("string", value));
            return None;
        };
        self.length(text, path, min, max)
            .then(|| Value::String(text.clone()))
    }

    fn length(
        &mut self,
        text: &str,
        path: &[&str],
        min: Option<usize>,
        max: Option<usize>,
    ) -> bool {
        let length = text.encode_utf16().count();
        let before = self.issues.len();
        if let Some(min) = min
            && length < min
        {
            self.issue(
                path,
                format!("Too small: expected string to have >={min} characters"),
            );
        }
        if let Some(max) = max
            && length > max
        {
            self.issue(
                path,
                format!("Too big: expected string to have <={max} characters"),
            );
        }
        self.issues.len() == before
    }

    /// `.optional()`: `None` where the key is not there, else the field's check.
    fn optional<'k>(
        &mut self,
        fields: &Map<String, Value>,
        key: &'k str,
        check: impl FnOnce(&mut Self, Option<&Value>, &[&'k str]) -> Option<Value>,
    ) -> Option<Option<Value>> {
        let value = fields.get(key)?;
        Some(check(self, Some(value), &[key]))
    }

    /// `z.boolean()`.
    fn boolean(&mut self, value: Option<&Value>, path: &[&str]) -> Option<Value> {
        if let Some(Value::Bool(flag)) = value {
            return Some(Value::Bool(*flag));
        }
        self.issue(path, expected("boolean", value));
        None
    }

    /// `z.number().int().min(min)`, with `.max(max)` where given: a fraction stops the checks, a
    /// number past the safe integers does not.
    fn int(
        &mut self,
        value: Option<&Value>,
        path: &[&str],
        min: i64,
        max: Option<i64>,
    ) -> Option<Value> {
        const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
        let Some(x) = value
            .filter(|value| value.is_number())
            .and_then(Value::as_f64)
        else {
            self.issue(path, expected("number", value));
            return None;
        };
        if x.fract() != 0.0 {
            self.issue(path, "Invalid input: expected int, received number");
            return None;
        }
        let before = self.issues.len();
        if x > MAX_SAFE {
            self.issue(path, "Too big: expected int to be <=9007199254740991");
        }
        if x < -MAX_SAFE {
            self.issue(path, "Too small: expected int to be >=-9007199254740991");
        }
        #[allow(clippy::cast_precision_loss)]
        if x < min as f64 {
            self.issue(path, format!("Too small: expected number to be >={min}"));
        }
        #[allow(clippy::cast_precision_loss)]
        if let Some(max) = max
            && x > max as f64
        {
            self.issue(path, format!("Too big: expected number to be <={max}"));
        }
        (self.issues.len() == before).then(|| crate::ported::js::number(x))
    }

    fn done<T>(self, parsed: T) -> Result<T, Vec<String>> {
        if self.issues.is_empty() {
            Ok(parsed)
        } else {
            Err(self.issues)
        }
    }
}

/// One field's check: `None` where it is left out, else what zod passes on, or `None` with its
/// issues added.
type Field<'k> = dyn Fn(&mut Zod, Option<&Value>, &[&'k str]) -> Option<Option<Value>>;

/// `z.object({ … })`: each field in the schema's order, unknown keys left out.
fn shape<'k>(
    z: &mut Zod,
    fields: &Map<String, Value>,
    checks: &[(&'k str, &Field<'k>)],
) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, check) in checks {
        if let Some(Some(value)) = check(z, fields.get(*key), &[*key]) {
            out.insert((*key).to_owned(), value);
        }
    }
    out
}

/// A required string field, `.min(min)` where given.
fn required_string(
    min: Option<usize>,
) -> impl Fn(&mut Zod, Option<&Value>, &[&str]) -> Option<Option<Value>> {
    move |z, value, path| Some(z.string(value, path, min, None))
}

/// An optional string field, `.min(min)` where given, and `.nullable()` where `nullable`.
fn optional_string(
    min: Option<usize>,
    nullable: bool,
) -> impl Fn(&mut Zod, Option<&Value>, &[&str]) -> Option<Option<Value>> {
    move |z, value, path| match value {
        None => None,
        Some(Value::Null) if nullable => Some(Some(Value::Null)),
        value => Some(z.string(value, path, min, None)),
    }
}

/// `{ messageId: z.string().min(1), answer: z.string().min(1) }`.
fn check_message_answer(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z.object(args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[
                ("messageId", &required_string(Some(1))),
                ("answer", &required_string(Some(1))),
            ],
        )
    });
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `{ messageId: z.string().min(1) }`.
fn check_message_dismiss(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z
        .object(args)
        .map(|fields| shape(&mut z, fields, &[("messageId", &required_string(Some(1)))]));
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `{ projectId: z.string().min(1).optional() }`.
fn check_item_types_list(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z.object(args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[("projectId", &optional_string(Some(1), false))],
        )
    });
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `{ repositoryId: z.string().nullable().default(null) }`.
fn check_worktrees_list(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z.object(args).map(|fields| {
        let mut out = shape(
            &mut z,
            fields,
            &[("repositoryId", &optional_string(None, true))],
        );
        if !fields.contains_key("repositoryId") {
            out.insert("repositoryId".into(), Value::Null);
        }
        out
    });
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `{ pipelineId: z.string() }`, and the destination fixed: there is no person on this side of
/// it to answer a save dialog.
fn check_pipeline_export(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z.object(args).map(|fields| {
        let mut out = shape(&mut z, fields, &[("pipelineId", &required_string(None))]);
        out.insert("destination".into(), json!("document"));
        out
    });
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `{ document: z.string() }`.
fn check_pipeline_import_check(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z
        .object(args)
        .map(|fields| shape(&mut z, fields, &[("document", &required_string(None))]));
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `MEMORY_TOOL_BODY`: trimmed, then at least one character and at most the cap.
fn memory_body(z: &mut Zod, value: Option<&Value>, path: &[&str]) -> Option<Option<Value>> {
    let Some(Value::String(text)) = value else {
        z.issue(path, expected("string", value));
        return Some(None);
    };
    let trimmed = js_trim(text);
    Some(
        z.length(trimmed, path, Some(1), Some(MAX_MEMORY_ENTRY_CHARS))
            .then(|| Value::String(trimmed.to_owned())),
    )
}

/// `MEMORY_SCOPE_INPUT`.
fn memory_scope(z: &mut Zod, value: Option<&Value>, path: &[&str]) -> Option<Option<Value>> {
    let fields = z.object_at(value, path)?;
    let mut out = Map::new();
    match fields.get("kind") {
        Some(Value::String(kind))
            if ["project", "workspace", "container"].contains(&kind.as_str()) =>
        {
            out.insert("kind".into(), Value::String(kind.clone()));
        }
        _ => z.issue(
            path,
            "Invalid option: expected one of \"project\"|\"workspace\"|\"container\"",
        ),
    }
    if let Some(id) = z.string(fields.get("id"), path, Some(1), None) {
        out.insert("id".into(), id);
    }
    Some(Some(Value::Object(out)))
}

/// `{ scope: MEMORY_SCOPE_INPUT, body: MEMORY_TOOL_BODY }`.
fn check_memory_add(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z.object(args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[("scope", &memory_scope), ("body", &memory_body)],
        )
    });
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `{ id: MEMORY_ENTRY_ID, body: MEMORY_TOOL_BODY }`.
fn check_memory_edit(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z.object(args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[("id", &required_string(Some(1))), ("body", &memory_body)],
        )
    });
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `{ id: MEMORY_ENTRY_ID }`.
fn check_memory_entry(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::messages();
    let parsed = z
        .object(args)
        .map(|fields| shape(&mut z, fields, &[("id", &required_string(Some(1)))]));
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

/// `boundaryArguments(schema, "ticket").accepts`, before its schema: both spellings of one field
/// refused, each issue at EO's word, and the legacy spelling taken as EO's.
fn legacy_spellings(z: &mut Zod, args: &Value, pairs: &[(&str, &str)]) -> Option<Value> {
    let Value::Object(given) = args else {
        return Some(args.clone());
    };
    let before = z.issues.len();
    for (current, legacy) in pairs {
        if given.contains_key(*current) && given.contains_key(*legacy) {
            z.issue(
                &[current],
                format!(
                    "Send `{legacy}` or `{current}`, not both — they are two spellings of one field and EO will not guess which you meant. `{legacy}` is the spelling this boundary has always used and `{current}` is EO's own; either is taken."
                ),
            );
        }
    }
    if z.issues.len() != before {
        return None;
    }
    let mut out = given.clone();
    for (current, legacy) in pairs {
        if let Some(value) = out.shift_remove(*legacy) {
            out.insert((*current).to_owned(), value);
        }
    }
    Some(Value::Object(out))
}

/// `isRealCalendarDay(key)`: the day `new Date(year, month - 1, day)` reads back as the same
/// three numbers (a year below 100 is read as 19xx, so never does).
fn is_real_calendar_day(key: &str) -> bool {
    let mut parts = key.split('-').map(eo_js::string_to_number);
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let whole = |x: f64| x.is_finite() && x.fract() == 0.0 && x.abs() < 1e9;
    if !whole(year)
        || !whole(month)
        || !whole(day)
        || (0.0..100.0).contains(&year)
        || year.abs() > 275_000.0
    {
        return false;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "whole numbers under a billion"
    )]
    let (year, month, day) = (year as i64, month as i64, day as i64);
    let leap = (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// `LEGACY_SPEND_ARGS.accepts`: `SpendArgsSchema`, `ticketId` taken as `itemId`.
fn check_spend(args: &Value) -> Result<Map<String, Value>, Vec<String>> {
    let mut z = Zod::messages();
    let Some(args) = legacy_spellings(&mut z, args, &[("itemId", "ticketId")]) else {
        return Err(z.issues);
    };
    let date = |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
        let value = value?;
        let Value::String(text) = value else {
            z.issue(path, expected("string", Some(value)));
            return Some(None);
        };
        let bytes = text.as_bytes();
        let shaped = bytes.len() == 10
            && bytes.iter().enumerate().all(|(index, byte)| match index {
                4 | 7 => *byte == b'-',
                _ => byte.is_ascii_digit(),
            });
        if !shaped {
            z.issue(
                path,
                "date must be a calendar day written as \"YYYY-MM-DD\".",
            );
        }
        if !is_real_calendar_day(text) {
            z.issue(path, "date must be a day that exists: \"2026-02-31\" is not one, and would be answered with 3 March's spend labelled 2026-02-31.");
            return Some(None);
        }
        Some(shaped.then(|| value.clone()))
    };
    let parsed = z.object(&args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[
                ("itemId", &optional_string(Some(1), false)),
                ("date", &date),
            ],
        )
    });
    z.done(parsed.unwrap_or_default())
}

/// `RunEventsArgsSchema`: the run, and where to read from (0 where not said).
fn check_run_events(args: &Value) -> Result<(Value, Value), Vec<String>> {
    let mut z = Zod::messages();
    let mut parsed = (Value::Null, json!(0));
    if let Some(fields) = z.object(args) {
        if let Some(run) = z.string(fields.get("runId"), &["runId"], None, None) {
            parsed.0 = run;
        }
        if let Some(from) = fields.get("fromSeq") {
            let mut issues = Vec::new();
            let rule = crate::ported::knowledge_writes::Rule::Int {
                min: 0.0,
                above: false,
                max: None,
                nullable: false,
            };
            if let Some(from) =
                crate::ported::knowledge_writes::held(&rule, Some(from), &mut issues)
            {
                parsed.1 = from;
            }
            for issue in issues {
                z.issue(&["fromSeq"], issue);
            }
        }
    }
    z.done(parsed)
}

/// `JiraConfigPatchSchema`, its issues by path.
fn check_jira_config(args: &Value) -> Result<Map<String, Value>, Vec<String>> {
    let mut z = Zod::paths();
    let fields_record =
        |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
            let value = value?;
            if value.is_object() {
                return Some(Some(value.clone()));
            }
            z.issue(path, expected("record", Some(value)));
            Some(None)
        };
    let boolean = |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
        value.map(|value| z.boolean(Some(value), path))
    };
    let parsed = z.object(args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[
                ("repositoryId", &required_string(None)),
                ("fields", &fields_record),
                ("createByDefault", &boolean),
                ("featureIssueType", &optional_string(Some(1), false)),
                ("storyIssueType", &optional_string(Some(1), false)),
            ],
        )
    });
    z.done(parsed.unwrap_or_default())
}

/// `LEGACY_GUARD_PATCH.accepts`: `GuardConfigSchema.partial()`, the two renamed fields taken in
/// either spelling, its issues by path.
fn check_guard_patch(args: &Value) -> Result<Map<String, Value>, Vec<String>> {
    let mut z = Zod::paths();
    let pairs = [
        ("perItemAttemptLimit", "perTicketAttemptLimit"),
        ("perItemBudgetCents", "perTicketBudgetCents"),
    ];
    let Some(args) = legacy_spellings(&mut z, args, &pairs) else {
        return Err(z.issues);
    };
    let mut out = Map::new();
    if let Some(fields) = z.object(&args) {
        for (key, rule, _) in crate::ported::knowledge_writes::guard_fields() {
            let Some(value) = fields.get(key) else {
                continue;
            };
            let mut issues = Vec::new();
            if let Some(held) =
                crate::ported::knowledge_writes::held(&rule, Some(value), &mut issues)
            {
                out.insert(key.to_owned(), held);
            }
            for issue in issues {
                z.issue(&[key], issue);
            }
        }
    }
    z.done(out)
}

/// `AgentPatchSchema`: `agents:save`'s request, `.partial()` — whose defaults zod still applies, so
/// `model` arrives as null and `enabled` as true when neither is sent — its issues by path.
fn check_agent_patch(args: &Value) -> Result<Map<String, Value>, Vec<String>> {
    let mut z = Zod::paths();
    let role = |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
        let value = value?;
        let Value::String(text) = value else {
            z.issue(path, expected("string", Some(value)));
            return Some(None);
        };
        let fits = !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !fits {
            z.issue(path, "Use lowercase letters, digits and underscores.");
        }
        Some(fits.then(|| value.clone()))
    };
    let model = |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
        match value {
            None | Some(Value::Null) => Some(Some(Value::Null)),
            value => Some(z.string(value, path, None, None)),
        }
    };
    let enabled = |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
        match value {
            None => Some(Some(Value::Bool(true))),
            value => Some(z.boolean(value, path)),
        }
    };
    let config = |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
        let fields = z.object_at(Some(value?), path)?;
        if let Some(sandboxed) = fields.get("sandboxed")
            && !sandboxed.is_null()
            && !sandboxed.is_boolean()
        {
            let mut at = path.to_vec();
            at.push("sandboxed");
            z.issue(&at, expected("boolean", Some(sandboxed)));
            return Some(None);
        }
        Some(Some(Value::Object(fields.clone())))
    };
    let parsed = z.object(args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[
                ("id", &optional_string(None, false)),
                ("name", &optional_string(Some(1), false)),
                ("role", &role),
                ("provider", &optional_string(Some(1), false)),
                ("model", &model),
                ("instructions", &optional_string(None, false)),
                ("enabled", &enabled),
                ("config", &config),
                ("projectId", &optional_string(None, true)),
            ],
        )
    });
    z.done(parsed.unwrap_or_default())
}

/// `z.object({ jobId: z.string().min(1), archiveItems: z.boolean().optional() })`, by path.
fn check_job_delete(args: &Value) -> Result<Value, Vec<String>> {
    let mut z = Zod::paths();
    let archive = |z: &mut Zod, value: Option<&Value>, path: &[&str]| -> Option<Option<Value>> {
        value.map(|value| z.boolean(Some(value), path))
    };
    let parsed = z.object(args).map(|fields| {
        shape(
            &mut z,
            fields,
            &[
                ("jobId", &required_string(Some(1))),
                ("archiveItems", &archive),
            ],
        )
    });
    z.done(parsed.map(Value::Object).unwrap_or_default())
}

// ── Built by hand ────────────────────────────────────────────────────

/// The tools `catalog.ts` builds by hand, and the `channelTool`s it wraps in a run of its own
/// (`withMemoryToolBodyCap`, `withoutWebhookUnattended`, `withMachineSpecificSteps`,
/// `jobWriteTool`).
fn hand(canonical: &str) -> Option<Hand> {
    let run = |run: HandRun| Some(Hand { run, whole: None });
    match canonical {
        "runtime_status" => run(runtime_status),
        "runtime_describe" => run(runtime_describe),
        "spend_read" => run(spend_read),
        "run_events" => Some(Hand {
            run: run_events,
            whole: Some(run_events_whole),
        }),
        "agent_attachments_list" => run(agent_attachments_list),
        "agent_attachments_set" => run(agent_attachments_set),
        "jira_save_config" => run(jira_save_config),
        "guardrails_set" => run(guardrails_set),
        "agent_save" => run(agent_save),
        "project_set_active" => run(project_set_active),
        "pipeline_manage" => run(pipeline_manage),
        "pipeline_save" => run(pipeline_save),
        "memory_add" => run(memory_add),
        "memory_edit" => run(memory_edit),
        "memory_retire" => run(memory_retire),
        "memory_restore" => run(memory_restore),
        "memory_consolidation_restore" => run(memory_consolidation_restore),
        "job_create" => run(job_create),
        "job_update" => run(job_update),
        "job_delete" => run(job_delete),
        _ => None,
    }
}

/// A run's future.
type Ran = Pending<Result<Outcome, String>>;

/// A channel's answer, or the failure the tool answers with (`ask` in catalog.ts). The failure is
/// the tool's answer as it is, returned through `?` by every caller, so it is not boxed.
#[allow(clippy::result_large_err)]
async fn asked(
    dispatch: &Stamping,
    channel: &str,
    payload: Option<Value>,
) -> Result<Value, Outcome> {
    let answer = dispatch.call(channel, payload).await;
    if answer["ok"] == Value::Bool(true) {
        Ok(answer["data"].clone())
    } else {
        Err(failed(&answer))
    }
}

/// `{ ok: false, message: result.error.message, issues? }`.
fn failed(answer: &Value) -> Outcome {
    let error = &answer["error"];
    Outcome::Failed {
        message: words(&error["message"]),
        issues: error["issues"]
            .as_array()
            .map(|issues| issues.iter().map(words).collect())
            .unwrap_or_default(),
    }
}

/// A failure the tool words itself.
fn refused_outright(message: impl Into<String>) -> Outcome {
    Outcome::Failed {
        message: message.into(),
        issues: Vec::new(),
    }
}

fn answered(text: impl Into<String>, data: Value, refused: bool) -> Outcome {
    Outcome::Answered {
        text: Value::String(text.into()),
        data,
        refused,
    }
}

/// `'Invalid arguments for "tool".'`, and what follows it, over zod's issues.
fn invalid(tool: &str, after: &str, issues: Vec<String>) -> Outcome {
    Outcome::Failed {
        message: format!("Invalid arguments for \"{tool}\".{after}"),
        issues,
    }
}

/// `let x = match asked(…).await { Ok(x) => x, Err(failed) => return Ok(failed) }`.
macro_rules! ask {
    ($dispatch:expr, $channel:expr, $payload:expr) => {
        match asked(&$dispatch, $channel, $payload).await {
            Ok(data) => data,
            Err(failed) => return Ok(failed),
        }
    };
}

/// `Object.keys(RUNTIMES)`: the backends EO knows how to fetch a CLI for.
const MANAGED_PROVIDERS: [&str; 2] = ["claude", "codex"];

fn runtime_status(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let mut z = Zod::messages();
        let fields = match z.object(&args) {
            Some(fields) => fields,
            None => return Ok(invalid("runtime_status", "", z.issues)),
        };
        let provider = z.optional(fields, "provider", |z, value, path| {
            z.string(value, path, Some(1), None)
        });
        if !z.issues.is_empty() {
            return Ok(invalid("runtime_status", "", z.issues));
        }
        let providers: Vec<Value> = match provider.flatten() {
            Some(provider) => vec![provider],
            None => MANAGED_PROVIDERS.iter().map(|id| json!(id)).collect(),
        };
        let mut entries = Vec::new();
        for provider in providers {
            let data = ask!(
                dispatch,
                "runtime:status",
                Some(json!({ "provider": provider }))
            );
            entries.push(json!({ "provider": provider, "runtime": data["runtime"] }));
        }
        let entries = Value::Array(entries);
        let text = port::render_runtimes(entries.clone())?;
        Ok(answered(text, json!({ "runtimes": entries }), false))
    })
}

fn runtime_describe(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let mut z = Zod::messages();
        let provider = z
            .object(&args)
            .and_then(|fields| z.string(fields.get("provider"), &["provider"], Some(1), None));
        let Some(provider) = provider.filter(|_| z.issues.is_empty()) else {
            return Ok(invalid("runtime_describe", "", z.issues));
        };
        let status = ask!(
            dispatch,
            "runtime:status",
            Some(json!({ "provider": provider }))
        );
        let runtime = status["runtime"].clone();
        if runtime.is_null() {
            let name = words(&provider);
            return Ok(answered(
                format!(
                    "`{name}` has no managed runtime: it either runs inside EO's own process and fetches nothing, or it is not a backend EO knows. Either way there is nothing to download and nothing to price — runtime_status lists the ones there are."
                ),
                json!({ "provider": provider, "runtime": null, "description": null }),
                false,
            ));
        }
        let description = ask!(
            dispatch,
            "runtime:describe",
            Some(json!({ "provider": provider }))
        );
        let text = port::render_runtime_description(runtime.clone(), description.clone())?;
        Ok(answered(
            text,
            json!({ "provider": provider, "runtime": runtime, "description": description }),
            false,
        ))
    })
}

fn spend_read(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let parsed = match check_spend(&args) {
            Ok(parsed) => parsed,
            Err(issues) => return Ok(invalid("spend_read", "", issues)),
        };
        let daily = match parsed.get("date") {
            Some(date) => json!({ "date": date }),
            None => json!({}),
        };
        let day = ask!(dispatch, "costs:getDaily", Some(daily));
        let item = match parsed.get("itemId") {
            None => Value::Null,
            Some(item_id) => {
                let spent = ask!(
                    dispatch,
                    "costs:getForItem",
                    Some(json!({ "itemId": item_id }))
                );
                json!({ "itemId": spent["itemId"], "costCents": spent["costCents"], "sideCalls": spent["sideCalls"] })
            }
        };
        let report = json!({
            "date": day["date"],
            "dailyCostCents": day["costCents"],
            "dailySideCalls": day["sideCalls"],
            "dailyTrialCostCents": day["trialCostCents"],
            "item": item,
        });
        let text = port::render_spend(report.clone())?;
        Ok(answered(text, report, false))
    })
}

/// `RUN_EVENTS_PAGE`: the channel's own largest page.
const RUN_EVENTS_PAGE: u32 = 1000;

fn run_events(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let (run_id, from_seq) = match check_run_events(&args) {
            Ok(parsed) => parsed,
            Err(issues) => return Ok(invalid("run_events", "", issues)),
        };
        let page = ask!(
            dispatch,
            "runs:listEvents",
            Some(json!({ "runId": run_id, "fromSeq": from_seq }))
        );
        let text = port::render_run_events(page.clone())?;
        Ok(answered(text, page, false))
    })
}

fn run_events_whole(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let (run_id, from_seq) = match check_run_events(&args) {
            Ok(parsed) => parsed,
            Err(issues) => return Ok(invalid("run_events", "", issues)),
        };
        let mut events = Vec::new();
        let mut from_seq = from_seq;
        let mut total = json!(0);
        while !from_seq.is_null() {
            let page = ask!(
                dispatch,
                "runs:listEvents",
                Some(json!({ "runId": run_id, "fromSeq": from_seq, "limit": RUN_EVENTS_PAGE }))
            );
            if let Some(page_events) = page["events"].as_array() {
                events.extend(page_events.iter().cloned());
            }
            from_seq = page.get("nextSeq").cloned().unwrap_or(Value::Null);
            total = page.get("total").cloned().unwrap_or(Value::Null);
        }
        let data = json!({ "events": events, "nextSeq": null, "total": total });
        let text = port::render_run_events(data.clone())?;
        Ok(answered(text, data, false))
    })
}

fn agent_attachments_list(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let attachments = ask!(dispatch, "agentAttachments:list", Some(args.clone()));
        let cli_tools = ask!(dispatch, "agentCliTools:list", Some(args));
        let mut by_agent: Vec<(String, Value)> = Vec::new();
        for row in list(&cli_tools["attachments"]) {
            let agent = words(&row["agentId"]);
            by_agent.retain(|(id, _)| *id != agent);
            by_agent.push((agent, row["cliToolIds"].clone()));
        }
        let listed: HashSet<String> = list(&attachments["attachments"])
            .iter()
            .map(|row| words(&row["agentId"]))
            .collect();
        let mut rows = Vec::new();
        for row in list(&attachments["attachments"]) {
            let agent = words(&row["agentId"]);
            let mut row = row.as_object().cloned().unwrap_or_default();
            let ids = by_agent
                .iter()
                .find(|(id, _)| *id == agent)
                .map_or_else(|| json!([]), |(_, ids)| ids.clone());
            row.insert("cliToolIds".into(), ids);
            rows.push(Value::Object(row));
        }
        for row in list(&cli_tools["attachments"]) {
            let ids = &row["cliToolIds"];
            if listed.contains(&words(&row["agentId"])) || ids.as_array().is_none_or(Vec::is_empty)
            {
                continue;
            }
            rows.push(json!({ "agentId": row["agentId"], "mcpServerIds": [], "skillIds": [], "cliToolIds": ids }));
        }
        let data = json!({ "attachments": rows });
        let text = port::render_agent_attachments(data.clone())?;
        Ok(answered(text, data, false))
    })
}

/// `CLI_TOOL_ATTACH_ADMIN_REFUSAL`.
const CLI_TOOL_ATTACH_ADMIN_REFUSAL: &str = "Nothing was attached or detached: which command-line tools an agent is told about is a person's decision. Offer a `cliToolsAssign` card instead, and the person presses it. Several asked for at once are several cards in one reply's `cards` — at most 20, each one decision the person presses on its own, and on their own, with no draft, modules, change or proposals beside them. Nothing has changed.";

fn agent_attachments_set(dispatch: Rc<Stamping>, args: Value, audience: Audience) -> Ran {
    Box::pin(async move {
        if let Some((agent, id, attached)) = cli_tool_attachment(&args) {
            if audience != Audience::External {
                return Ok(answered(
                    CLI_TOOL_ATTACH_ADMIN_REFUSAL,
                    json!({ "attachments": null, "problem": CLI_TOOL_ATTACH_ADMIN_REFUSAL }),
                    true,
                ));
            }
            let ticked = ask!(
                dispatch,
                "agentCliTools:set",
                Some(json!({ "agentId": agent, "cliToolId": id, "attached": attached }))
            );
            if ticked["attachments"].is_null() {
                let problem = or(&Js::of(&ticked).get("problem")?, "it refused.");
                return Ok(answered(
                    format!("Nothing was attached or detached: {problem} Nothing has changed."),
                    ticked,
                    true,
                ));
            }
            let tools = asked(
                &dispatch,
                "cliTools:list",
                Some(json!({ "includeArchived": true })),
            )
            .await;
            let tools = tools.map_or(Value::Null, |data| data["cliTools"].clone());
            let text = port::render_agent_cli_tool_set(ticked.clone(), tools)?;
            return Ok(answered(text, ticked, false));
        }
        let data = ask!(dispatch, "agentAttachments:set", Some(args));
        if data["attachments"].is_null() {
            let problem = or(&Js::of(&data).get("problem")?, "it refused.");
            return Ok(answered(
                format!("Nothing was attached or detached: {problem} Nothing has changed."),
                data,
                true,
            ));
        }
        // A listing that failed does not fail the tool: the tick is already written.
        let servers = asked(
            &dispatch,
            "mcpServers:list",
            Some(json!({ "includeArchived": true })),
        )
        .await;
        let skills = asked(
            &dispatch,
            "skills:list",
            Some(json!({ "includeArchived": true })),
        )
        .await;
        let text = port::render_agent_attachment_set(
            data.clone(),
            servers.map_or(Value::Null, |data| data["servers"].clone()),
            skills.map_or(Value::Null, |data| data["skills"].clone()),
        )?;
        Ok(answered(text, data, false))
    })
}

/// `AgentAttachmentSetArgsSchema.safeParse(args)`, where it parses and names a command-line tool.
fn cli_tool_attachment(args: &Value) -> Option<(String, String, bool)> {
    let fields = args.as_object()?;
    let agent = fields.get("agentId")?.as_str()?;
    let kind = fields.get("kind")?.as_str()?;
    let id = fields.get("id")?.as_str()?;
    let attached = fields.get("attached")?.as_bool()?;
    (["mcpServer", "skill", "cliTool"].contains(&kind) && kind == "cliTool")
        .then(|| (agent.to_owned(), id.to_owned(), attached))
}

fn jira_save_config(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let patch = match check_jira_config(&args) {
            Ok(patch) => patch,
            Err(issues) => {
                return Ok(invalid(
                    "jira_save_config",
                    " Nothing has been written.",
                    issues,
                ));
            }
        };
        let listed = ask!(dispatch, "repositories:list", None);
        let wanted = &patch["repositoryId"];
        let Some(current) = list(&listed["repositories"])
            .iter()
            .find(|repository| repository["id"] == *wanted)
            .cloned()
        else {
            return Ok(refused_outright(format!(
                "EO has no repository with id \"{}\". Call repositories_list for the ones that exist. Nothing has been written.",
                words(wanted)
            )));
        };
        let jira = &current["jira"];
        let pick = |key: &str, fallback: Value| match patch.get(key) {
            Some(value) if !value.is_null() => value.clone(),
            _ => match jira.get(key) {
                Some(value) if !value.is_null() => value.clone(),
                _ => fallback,
            },
        };
        let merged = json!({
            "repositoryId": current["id"],
            "fields": pick("fields", json!({})),
            "createByDefault": pick("createByDefault", Value::Null),
            "featureIssueType": pick("featureIssueType", json!("Epic")),
            "storyIssueType": pick("storyIssueType", json!("Story")),
        });
        // `patch.createByDefault ?? current.jira.createByDefault`: undefined where neither has one.
        let mut merged = merged;
        if merged["createByDefault"].is_null()
            && !jira.get("createByDefault").is_some_and(Value::is_null)
            && let Some(fields) = merged.as_object_mut()
        {
            fields.shift_remove("createByDefault");
        }
        let data = ask!(dispatch, "jira:saveConfig", Some(merged.clone()));
        if !Js::of(&data).get("ok")?.truthy() {
            let problem = or(&Js::of(&data).get("problem")?, "EO refused.");
            return Ok(answered(format!("Nothing changed: {problem}"), data, true));
        }
        let fields: Vec<String> = merged["fields"]
            .as_object()
            .map(|fields| fields.keys().cloned().collect())
            .unwrap_or_default();
        let creates = if Js::of(&merged).get("createByDefault")?.truthy() {
            "creates a Jira issue without being asked"
        } else {
            "creates no Jira issue unless someone asks for one"
        };
        let text = [
            format!(
                "Saved. {} creates {} for features and {} for stories, and a new ticket {creates}.",
                words(&current["name"]),
                words(&merged["featureIssueType"]),
                words(&merged["storyIssueType"])
            ),
            format!(
                "Extra fields sent on create: {}.",
                if fields.is_empty() {
                    "none".to_owned()
                } else {
                    fields.join(", ")
                }
            ),
            "jira_test proves Jira will accept that; repositories_list reads it back.".to_owned(),
        ]
        .join("\n");
        Ok(answered(text, data, false))
    })
}

fn guardrails_set(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let patch = match check_guard_patch(&args) {
            Ok(patch) => patch,
            Err(issues) => {
                return Ok(invalid(
                    "guardrails_set",
                    " Nothing has been written.",
                    issues,
                ));
            }
        };
        let current = ask!(dispatch, "guards:get", None);
        let mut merged = current.as_object().cloned().unwrap_or_default();
        for (key, value) in patch {
            merged.insert(key, value);
        }
        let data = ask!(dispatch, "guards:set", Some(Value::Object(merged)));
        let text = port::render_guards_written(data.clone())?;
        let refused = !Js::of(&data).get("saved")?.truthy();
        Ok(answered(text, data, refused))
    })
}

/// `AGENT_CREATE_FIELDS`.
const AGENT_CREATE_FIELDS: [&str; 4] = ["name", "role", "provider", "instructions"];

fn agent_save(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let patch = match check_agent_patch(&args) {
            Ok(patch) => patch,
            Err(issues) => return Ok(invalid("agent_save", " Nothing has been written.", issues)),
        };
        let Some(id) = patch.get("id") else {
            let missing: Vec<&str> = AGENT_CREATE_FIELDS
                .iter()
                .copied()
                .filter(|field| !patch.contains_key(*field))
                .collect();
            if !missing.is_empty() {
                return Ok(refused_outright(format!(
                    "Creating an agent needs {}. Pass an existing agent's id from agents_list if you meant to edit one instead. Nothing has been created.",
                    missing.join(", ")
                )));
            }
            let saved = dispatch
                .call("agents:save", Some(Value::Object(patch)))
                .await;
            return saved_agent(&saved);
        };
        let listed = ask!(dispatch, "agents:listDetailed", None);
        let Some(current) = list(&listed["agents"])
            .iter()
            .find(|agent| agent["id"] == *id)
            .cloned()
        else {
            return Ok(refused_outright(format!(
                "EO has no agent with id \"{}\". Call agents_list for the ones that exist. Nothing has been written.",
                words(id)
            )));
        };
        if let Some(role) = patch.get("role")
            && *role != current["role"]
        {
            let staffs = words(&current["role"]);
            return Ok(refused_outright(format!(
                "EO does not change an agent's role after it is created. {} staffs `{staffs}`, and a pipeline step names the role rather than the agent — so renaming it would leave every step owned by `{staffs}` with nobody to dispatch to. Create a second agent on `{}` instead, or leave role out to change everything else about this one. Nothing has been written.",
                words(&current["name"]),
                words(role)
            )));
        }
        let either = |key: &str| match patch.get(key) {
            Some(value) if !value.is_null() => value.clone(),
            _ => current[key].clone(),
        };
        let defined = |key: &str| {
            patch
                .get(key)
                .cloned()
                .unwrap_or_else(|| current[key].clone())
        };
        let mut config = current["config"].as_object().cloned().unwrap_or_default();
        if let Some(Value::Object(sent)) = patch.get("config") {
            for (key, value) in sent {
                if value.is_null() {
                    config.shift_remove(key);
                } else {
                    config.insert(key.clone(), value.clone());
                }
            }
        }
        let saved = dispatch
            .call(
                "agents:save",
                Some(json!({
                    "id": current["id"],
                    "name": either("name"),
                    "role": current["role"],
                    "provider": either("provider"),
                    "model": defined("model"),
                    "instructions": either("instructions"),
                    "enabled": either("enabled"),
                    "config": config,
                    "projectId": defined("projectId"),
                })),
            )
            .await;
        saved_agent(&saved)
    })
}

/// `savedAgent(result)`.
fn saved_agent(answer: &Value) -> Result<Outcome, String> {
    if answer["ok"] != Value::Bool(true) {
        return Ok(failed(answer));
    }
    let data = answer["data"].clone();
    let shown = Js::of(&data);
    if !shown.get("saved")?.truthy() {
        return Ok(answered(
            or(&shown.get("problem")?, "Nothing was saved."),
            data,
            true,
        ));
    }
    let text = port::render_agent_saved(data.clone())?;
    Ok(Outcome::Answered {
        text,
        data,
        refused: false,
    })
}

fn project_set_active(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let mut z = Zod::paths();
        let id = z
            .object(&args)
            .and_then(|fields| z.string(fields.get("id"), &["id"], None, None));
        let Some(id) = id.filter(|_| z.issues.is_empty()) else {
            return Ok(invalid(
                "project_set_active",
                " The window is still showing whatever it was.",
                z.issues,
            ));
        };
        let listed = ask!(dispatch, "projects:list", None);
        let Some(wanted) = list(&listed["projects"])
            .iter()
            .find(|project| project["id"] == id)
            .cloned()
        else {
            return Ok(refused_outright(format!(
                "EO has no project with id \"{}\". Call projects_list for the ones that exist. The window is still showing whatever it was showing.",
                words(&id)
            )));
        };
        if !wanted["archivedAt"].is_null() {
            return Ok(refused_outright(format!(
                "\"{}\" is archived, so there is no board of it to show. Restore it with project_restore first. The window is still showing whatever it was showing.",
                words(&wanted["name"])
            )));
        }
        let data = ask!(dispatch, "projects:setActive", Some(json!({ "id": id })));
        let text = format!(
            "The app window is now showing {} (id: {}). That is what the person at the keyboard is looking at.",
            words(&wanted["name"]),
            or(&Js::of(&data).get("activeProjectId")?, "none")
        );
        Ok(answered(text, data, false))
    })
}

/// `pipelineNamed(pipelines, projectId, name, exceptId)`.
fn pipeline_named(
    pipelines: &Value,
    project: Option<&Value>,
    name: &str,
    except: Option<&Value>,
) -> Option<Value> {
    let wanted = js_trim(name).to_lowercase();
    list(pipelines)
        .iter()
        .find(|pipeline| {
            pipeline["archivedAt"].is_null()
                && except.is_none_or(|except| pipeline["id"] != *except)
                && project.is_none_or(|project| {
                    pipeline["projectId"] == *project || pipeline["projectId"].is_null()
                })
                && pipeline["name"]
                    .as_str()
                    .is_some_and(|name| js_trim(name).to_lowercase() == wanted)
        })
        .cloned()
}

/// `pipelineRefusal(problem)`.
fn pipeline_refusal(problem: String) -> Outcome {
    let data = json!({ "created": false, "pipeline": null, "problem": problem });
    answered(problem, data, true)
}

fn pipeline_manage(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let mut z = Zod::messages();
        let mut input = Map::new();
        if let Some(fields) = z.object(&args) {
            for (key, min, nullable) in [
                ("id", None, false),
                ("projectId", None, false),
                ("name", Some(1), false),
                ("icon", None, true),
            ] {
                let Some(value) = fields.get(key) else {
                    continue;
                };
                let checked = if nullable && value.is_null() {
                    Some(Value::Null)
                } else {
                    z.string(Some(value), &[key], min, None)
                };
                if let Some(checked) = checked {
                    input.insert(key.to_owned(), checked);
                }
            }
        }
        if !z.issues.is_empty() {
            return Ok(invalid("pipeline_manage", "", z.issues));
        }
        let name = input.get("name").and_then(Value::as_str);
        let Some(id) = input.get("id") else {
            let Some(name) = name else {
                return Ok(refused_outright(
                    "pipeline_manage needs a `name` to create a pipeline, or the `id` of one to change. It was given neither.",
                ));
            };
            let Some(project) = input.get("projectId") else {
                return Ok(refused_outright(
                    "Creating a pipeline needs the `projectId` it belongs to — read one from projects_list. To change a pipeline that already exists, pass its `id` instead.",
                ));
            };
            let listed = ask!(
                dispatch,
                "pipelines:list",
                Some(json!({ "includeArchived": true }))
            );
            if let Some(clash) = pipeline_named(&listed["pipelines"], Some(project), name, None) {
                let clash_id = words(&clash["id"]);
                return Ok(pipeline_refusal(format!(
                    "Nothing was created: this project already has a pipeline called \"{}\" (id: {clash_id}), and work is placed on a pipeline by name. Pick another name, or pass id: \"{clash_id}\" to rename that one. Nothing has changed.",
                    words(&clash["name"])
                )));
            }
            let mut create = json!({ "projectId": project, "name": name });
            if let Some(icon) = input.get("icon") {
                create["icon"] = icon.clone();
            }
            let created = ask!(dispatch, "pipelines:create", Some(create));
            let pipeline = created["pipeline"].clone();
            if pipeline.is_null() {
                return Ok(pipeline_refusal(or(
                    &Js::of(&created).get("problem")?,
                    "Nothing was created.",
                )));
            }
            return Ok(answered(
                format!(
                    "Created \"{}\" (id: {}). It has no steps, no entry step and no routes, so nothing can be placed on it and nothing runs through it yet — publish a graph into it with pipeline_save, naming that id.",
                    words(&pipeline["name"]),
                    words(&pipeline["id"])
                ),
                json!({ "created": true, "pipeline": pipeline }),
                false,
            ));
        };
        if name.is_none() && !input.contains_key("icon") {
            return Ok(refused_outright(
                "Nothing to change: pass `name`, `icon`, or both, beside `id`. A pipeline's steps and routes are published with pipeline_save, not here.",
            ));
        }
        let listed = ask!(
            dispatch,
            "pipelines:list",
            Some(json!({ "includeArchived": true }))
        );
        let Some(target) = list(&listed["pipelines"])
            .iter()
            .find(|pipeline| pipeline["id"] == *id)
            .cloned()
        else {
            return Ok(pipeline_refusal(format!(
                "EO has no pipeline with id \"{}\". Read the ids from pipelines_list. Nothing has changed.",
                words(id)
            )));
        };
        if let Some(name) = name
            && let Some(clash) = pipeline_named(
                &listed["pipelines"],
                Some(&target["projectId"]).filter(|project| !project.is_null()),
                name,
                Some(&target["id"]),
            )
        {
            return Ok(pipeline_refusal(format!(
                "EO did not rename it: this project already has a pipeline called \"{}\" (id: {}), and work is placed on a pipeline by name. Pick another name. Nothing has changed.",
                words(&clash["name"]),
                words(&clash["id"])
            )));
        }
        let mut renamed = json!({ "id": id });
        if let Some(name) = input.get("name") {
            renamed["name"] = name.clone();
        }
        if let Some(icon) = input.get("icon") {
            renamed["icon"] = icon.clone();
        }
        let updated = ask!(dispatch, "pipelines:update", Some(renamed));
        let pipeline = updated["pipeline"].clone();
        let shown = Js::of(&pipeline);
        Ok(answered(
            format!(
                "Pipeline {} is now called \"{}\". Its steps and routes are untouched — pipeline_save is what changes those.",
                shown.get("id")?.to_js_string(),
                shown.get("name")?.to_js_string()
            ),
            json!({ "created": false, "pipeline": pipeline }),
            false,
        ))
    })
}

/// `pipeline_save`'s `channelTool`: `PipelineSaveInputSchema` less `restoredFrom` and `actions`.
fn pipeline_save_spec() -> Spec {
    Spec::new(
        "pipeline:save",
        |d, _| text(port::render_pipeline_saved(d.clone())),
        None,
    )
    .input(Input::Without(&["restoredFrom", "actions"]))
}

/// `WEBHOOK_UNATTENDED_AGENT_REFUSAL`.
const WEBHOOK_UNATTENDED_AGENT_REFUSAL: &str = "Nothing was published. Letting a pipeline send what a webhook delivers without a person reading it first is a risk only a person may accept, and no tool can turn it on. Tell the person what it does — text from outside the organisation reaches a step that sends, unread — and that they turn it on themselves through EO's assistant, by pressing the button on the card it offers (\"Send webhook items on without a person reading them\"). If you are that assistant, return `card` with the kind `pipelineWebhookUnattended`. The setting is only offered once a webhook job files onto the pipeline. Then send the graph again without `webhookUnattended`.";

/// `withoutWebhookUnattended(withMachineSpecificSteps(channelTool(…)))`.
fn pipeline_save(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let mut args = args;
        if let Value::Object(fields) = &mut args
            && let Some(asked) = fields.shift_remove("webhookUnattended")
            && asked != Value::Bool(false)
        {
            return Ok(refused_outright(WEBHOOK_UNATTENDED_AGENT_REFUSAL));
        }
        let outcome = super::tools::run_channel(
            &pipeline_save_spec(),
            "pipeline_save",
            args.clone(),
            &dispatch,
        )
        .await?;
        let Outcome::Answered {
            text,
            data,
            refused: false,
        } = outcome
        else {
            return Ok(outcome);
        };
        if data["saved"] != Value::Bool(true) {
            return Ok(Outcome::Answered {
                text,
                data,
                refused: false,
            });
        }
        let steps = args.get("steps").cloned().unwrap_or(Value::Null);
        let advice = match port::machine_specific::pipeline_machine_specific_warnings(steps) {
            Ok(warnings) => port::render_machine_specific(warnings, Some("the pipeline".into()))?,
            Err(_) => String::new(),
        };
        let text = if advice.is_empty() {
            text
        } else {
            Value::String(format!("{}{advice}", words(&text)))
        };
        Ok(Outcome::Answered {
            text,
            data,
            refused: false,
        })
    })
}

/// `MAX_MEMORY_ENTRY_CHARS`.
const MAX_MEMORY_ENTRY_CHARS: usize = 4_000;

/// `withMemoryToolBodyCap`: a body over what an entry holds, refused as a sentence before
/// anything is dispatched.
fn over_the_cap(tool: &str, args: &Value) -> Option<Outcome> {
    let body = js_trim(args.get("body")?.as_str()?);
    let length = body.encode_utf16().count();
    if length <= MAX_MEMORY_ENTRY_CHARS {
        return None;
    }
    let problem = format!(
        "The entry is {} characters, and {tool} writes at most {}. Nothing was written; shorten it, or split it into more than one entry.",
        thousands(length),
        thousands(MAX_MEMORY_ENTRY_CHARS)
    );
    Some(answered(
        problem.clone(),
        json!({ "ok": false, "problem": problem }),
        true,
    ))
}

/// A memory write: the panel's channel, its answer as `renderMemoryWritten(done)` words it.
fn memory_write(
    dispatch: Rc<Stamping>,
    tool: &'static str,
    channel: &'static str,
    check: super::tools::Check,
    render: super::tools::Render,
    args: Value,
) -> Ran {
    Box::pin(async move {
        if tool != "memory_retire"
            && tool != "memory_restore"
            && let Some(refused) = over_the_cap(tool, &args)
        {
            return Ok(refused);
        }
        let spec = Spec::new(
            channel,
            render,
            Some(|d, _| {
                if Js::of(d).get("ok")?.truthy() {
                    Ok(None)
                } else {
                    value_of(d, "problem")
                }
            }),
        )
        .input(Input::Parsed(check));
        super::tools::run_channel(&spec, tool, args, &dispatch).await
    })
}

fn memory_add(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    memory_write(
        dispatch,
        "memory_add",
        "memory:add",
        check_memory_add,
        |d, _| memory_written(d, "Added to memory, as a person's entry."),
        args,
    )
}

fn memory_edit(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    memory_write(
        dispatch,
        "memory_edit",
        "memory:edit",
        check_memory_edit,
        |d, _| {
            memory_written(
                d,
                "Edited. The old version is retired, and this is the entry now.",
            )
        },
        args,
    )
}

fn memory_retire(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    memory_write(
        dispatch,
        "memory_retire",
        "memory:retire",
        check_memory_entry,
        |d, _| {
            memory_written(
                d,
                "Retired. Runs are no longer given it; memory_restore puts it back.",
            )
        },
        args,
    )
}

fn memory_restore(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    memory_write(
        dispatch,
        "memory_restore",
        "memory:restore",
        check_memory_entry,
        |d, _| memory_written(d, "Restored. Runs are given it again."),
        args,
    )
}

/// `renderMemoryWritten(done)(data)`.
fn memory_written(d: &Value, done: &str) -> Result<Value, String> {
    let data = Js::of(d);
    if !data.get("ok")?.truthy() {
        return Ok(data.get("problem")?.to_value());
    }
    let entry = data.get("entry")?;
    let source = entry.get("source")?;
    let source = if source.get("type")?.is_str("person") {
        "a person"
    } else if source.get("extracted")?.to_value() == Value::Bool(true) {
        "extracted from a run"
    } else {
        "a run's note"
    };
    let retired = entry.get("retiredAt")?;
    let state = if retired.is_null() {
        "active".to_owned()
    } else {
        format!(
            "retired ({}) {}",
            or(&entry.get("retiredReason")?, "retired"),
            stamp(&retired)
        )
    };
    let scope = entry.get("scope")?;
    say(format!(
        "{done}\n\n{} · {} {} · {source} · {state} · written {}\n\n{}",
        entry.get("id")?.to_js_string(),
        scope.get("kind")?.to_js_string(),
        scope.get("id")?.to_js_string(),
        stamp(&entry.get("createdAt")?),
        entry.get("body")?.to_js_string()
    ))
}

fn memory_consolidation_restore(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        let restored = ask!(dispatch, "memory:restoreConsolidation", Some(args));
        if !Js::of(&restored).get("ok")?.truthy() {
            let problem = restored.get("problem").cloned().unwrap_or(Value::Null);
            return Ok(Outcome::Answered {
                text: problem.clone(),
                data: json!({ "ok": false, "problem": problem }),
                refused: true,
            });
        }
        let consolidation = &restored["consolidation"];
        let touched: HashSet<String> = list(&restored["changedIds"])
            .iter()
            .chain(list(&consolidation["retiredIds"]))
            .chain(list(&consolidation["writtenIds"]))
            .map(words)
            .collect();
        let scope = &consolidation["scope"];
        let read = asked(
            &dispatch,
            "memory:search",
            Some(json!({ "scopeKind": scope["kind"], "scopeId": scope["id"] })),
        )
        .await;
        let mut data = restored.as_object().cloned().unwrap_or_default();
        let entries: Vec<Value> = match &read {
            Ok(found) => list(&found["entries"])
                .iter()
                .filter(|entry| touched.contains(&words(&entry["id"])))
                .cloned()
                .collect(),
            Err(_) => Vec::new(),
        };
        data.insert("entries".into(), Value::Array(entries));
        let rendered = port::render_memory_consolidation_restored(Value::Object(data.clone()))?;
        match read {
            Ok(_) => Ok(answered(rendered, Value::Object(data), false)),
            // Restored all the same: the read is the only thing that failed.
            Err(Outcome::Failed { message, .. }) => {
                let unread = format!("Its entries could not be read back: {message}");
                data.insert("entriesUnread".into(), Value::String(unread.clone()));
                Ok(answered(
                    format!("{rendered}\n\n{unread}"),
                    Value::Object(data),
                    false,
                ))
            }
            Err(outcome @ Outcome::Answered { .. }) => Ok(outcome),
        }
    })
}

/// `JOB_DELETE_REFUSAL`.
const JOB_DELETE_REFUSAL: &str = "No job with that id is on the Jobs list. It has been deleted already, it never existed, or it is a conversation's job (a from-discussion job), which ends with its conversation rather than through this tool.";

/// `job_delete`'s `channelTool`.
fn job_delete_spec() -> Spec {
    Spec::new(
        "jobs:delete",
        |d, request| {
            let archived = if Js::of(request).get("archiveItems")?.truthy() {
                format!(
                    " Archived {} item(s) it filed.",
                    Js::of(d).get("archivedItemCount")?.to_js_string()
                )
            } else {
                " The items it filed are left where they are.".to_owned()
            };
            say(format!("Deleted the job.{archived}"))
        },
        Some(|d, _| {
            if Js::of(d).get("deleted")?.truthy() {
                return Ok(None);
            }
            Ok(Some(format!(
                "EO did not delete it: {JOB_DELETE_REFUSAL} Nothing has changed."
            )))
        }),
    )
}

/// `jobWriteTool(job_delete, …, guardedJobDelete)`: refused field by field, and a job the list
/// does not keep — a conversation's — answered as not deleted rather than archived with it.
fn job_delete(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        if let Err(issues) = check_job_delete(&args) {
            return Ok(invalid("job_delete", " Nothing has changed.", issues));
        }
        let spec = job_delete_spec();
        let prepared = match super::tools::prepare(&spec, "job_delete", args, false)? {
            Ok(prepared) => prepared,
            Err(outcome) => return Ok(outcome),
        };
        let job_id = prepared
            .payload
            .as_ref()
            .map_or(Value::Null, |payload| payload["jobId"].clone());
        let standing = dispatch
            .call("jobs:get", Some(json!({ "jobId": job_id })))
            .await;
        if standing["ok"] != Value::Bool(true) {
            return Ok(failed(&standing));
        }
        let answer = if standing["data"]["job"].is_null() {
            json!({ "ok": true, "data": { "deleted": false, "archivedItemCount": 0 } })
        } else {
            dispatch.call(spec.channel, prepared.payload.clone()).await
        };
        super::tools::finish(&spec, "job_delete", &answer, prepared)
    })
}

// ── job_create and job_update (W8 LC-1) ──────────────────────────────

/// `filledText(why)`: `z.string().refine(trim !== "", { error: "must not be blank — " + why })`.
fn filled_text(z: &mut Zod, value: Option<&Value>, path: &[&str], why: &str) -> Option<Value> {
    let text = z.string(value, path, None, None)?;
    if js_trim(text.as_str().unwrap_or_default()).is_empty() {
        z.issue(path, format!("must not be blank — {why}"));
        return None;
    }
    Some(text)
}

const JOB_NAME_WHY: &str = "it is what the Jobs list shows and what {{job}} expands to";

/// `.nullable().optional()` around a check: `None` where left out.
fn nullable_optional(
    z: &mut Zod,
    value: Option<&Value>,
    path: &[&str],
    check: impl FnOnce(&mut Zod, Option<&Value>, &[&str]) -> Option<Value>,
) -> Option<Option<Value>> {
    match value {
        None => None,
        Some(Value::Null) => Some(Some(Value::Null)),
        value => Some(check(z, value, path)),
    }
}

/// A key's path below `path`.
fn below<'p>(path: &[&'p str], key: &'p str) -> Vec<&'p str> {
    let mut path = path.to_vec();
    path.push(key);
    path
}

/// `z.record(z.string(), inner)`, with `.default({})` where it is left out.
fn record(z: &mut Zod, value: Option<&Value>, path: &[&str], strings: bool) -> Option<Value> {
    let fields = match value {
        None => return Some(json!({})),
        Some(Value::Object(fields)) => fields,
        other => {
            z.issue(path, expected("record", other));
            return None;
        }
    };
    let before = z.issues.len();
    let mut out = Map::new();
    for (key, item) in fields {
        if strings {
            if let Some(text) = z.string(Some(item), &below(path, key), None, None) {
                out.insert(key.clone(), text);
            }
        } else {
            out.insert(key.clone(), item.clone());
        }
    }
    (z.issues.len() == before).then_some(Value::Object(out))
}

/// `WebhookMappingSchema`: each field defaulted.
fn webhook_mapping(z: &mut Zod, value: Option<&Value>, path: &[&str]) -> Option<Value> {
    let fields = z.object_at(value, path)?;
    let text = |z: &mut Zod, key: &str| match fields.get(key) {
        None | Some(Value::Null) => Some(Value::Null),
        some => z.string(some, &below(path, key), None, None),
    };
    let title = text(z, "title");
    let body = text(z, "body");
    let event_key = text(z, "eventKey");
    let spec = record(z, fields.get("spec"), &below(path, "spec"), true);
    Some(json!({ "title": title?, "body": body?, "eventKey": event_key?, "spec": spec? }))
}

/// A discriminated union's refusal of a tag none of its options names: zod's sentence, or the
/// union's own `error` where it has one, at the tag's path.
fn no_option(z: &mut Zod, path: &[&str], tags: &[&str], error: Option<&str>) {
    let listed: Vec<String> = tags.iter().map(|tag| format!("'{tag}'")).collect();
    let message = error.map_or_else(
        || {
            format!(
                "Invalid discriminator value. Expected {}",
                listed.join(" | ")
            )
        },
        str::to_owned,
    );
    z.issue(&below(path, "kind"), message);
}

/// `JobScheduleSchema`.
fn job_schedule(z: &mut Zod, value: Option<&Value>, path: &[&str]) -> Option<Value> {
    let fields = z.object_at(value, path)?;
    let at = |key| below(path, key);
    match fields.get("kind").and_then(Value::as_str) {
        Some("daily") => {
            let hour = z.int(fields.get("hour"), &at("hour"), 0, Some(23));
            let minute = z.int(fields.get("minute"), &at("minute"), 0, Some(59));
            Some(json!({ "kind": "daily", "hour": hour?, "minute": minute? }))
        }
        Some("weekly") => {
            let weekday = z.int(fields.get("weekday"), &at("weekday"), 0, Some(6));
            let hour = z.int(fields.get("hour"), &at("hour"), 0, Some(23));
            let minute = z.int(fields.get("minute"), &at("minute"), 0, Some(59));
            Some(json!({ "kind": "weekly", "weekday": weekday?, "hour": hour?, "minute": minute? }))
        }
        Some("cron") => {
            let expression = z.string(fields.get("expression"), &at("expression"), Some(1), None);
            Some(json!({ "kind": "cron", "expression": expression? }))
        }
        _ => {
            no_option(z, path, &["daily", "weekly", "cron"], None);
            None
        }
    }
}

/// `AGENT_CREATED_TRIGGER`'s refusal of a kind it does not make.
const AGENT_TRIGGER_ERROR: &str =
    "must be manual, schedule or watch — a webhook job is not made over MCP";

/// The triggers a job tool takes: `AGENT_CREATED_TRIGGER` for `job_create`, and for `job_update`
/// the same three and `WEBHOOK_TRIGGER_EDIT`. A webhook edit's path and secret are kept as given,
/// to be refused against the job as it stands.
fn agent_trigger(
    z: &mut Zod,
    value: Option<&Value>,
    path: &[&str],
    webhook: bool,
) -> Option<Value> {
    let error = (!webhook).then_some(AGENT_TRIGGER_ERROR);
    let Some(Value::Object(fields)) = value else {
        let message = error.map_or_else(|| expected("object", value), str::to_owned);
        z.issue(path, message);
        return None;
    };
    let at = |key| below(path, key);
    match fields.get("kind").and_then(Value::as_str) {
        Some("manual") => Some(json!({ "kind": "manual" })),
        Some("schedule") => {
            let schedule = job_schedule(z, fields.get("schedule"), &at("schedule"));
            let zone = z.string(fields.get("timeZone"), &at("timeZone"), Some(1), None);
            let catch_up = match fields.get("catchUpWithinMinutes") {
                None => Some(json!(180)),
                some => z.int(some, &at("catchUpWithinMinutes"), 0, None),
            };
            Some(json!({
                "kind": "schedule",
                "schedule": schedule?,
                "timeZone": zone?,
                "catchUpWithinMinutes": catch_up?,
            }))
        }
        Some("watch") => {
            let module = z.string(fields.get("moduleId"), &at("moduleId"), Some(1), None);
            let inputs = record(z, fields.get("inputs"), &at("inputs"), false);
            let every = z.int(fields.get("everyMinutes"), &at("everyMinutes"), 1, None);
            let wait = match fields.get("waitWhileOpen") {
                None => Some(Value::Bool(false)),
                some => z.boolean(some, &at("waitWhileOpen")),
            };
            Some(json!({
                "kind": "watch",
                "moduleId": module?,
                "inputs": inputs?,
                "everyMinutes": every?,
                "waitWhileOpen": wait?,
            }))
        }
        Some("webhook") if webhook => {
            let mut out = Map::new();
            out.insert("kind".into(), json!("webhook"));
            let mut ok = true;
            for key in ["path", "secret"] {
                if let Some(given) = fields.get(key) {
                    match z.string(Some(given), &at(key), None, None) {
                        Some(text) => {
                            out.insert(key.into(), text);
                        }
                        None => ok = false,
                    }
                }
            }
            if let Some(given) = fields.get("mapping") {
                match webhook_mapping(z, Some(given), &at("mapping")) {
                    Some(mapping) => {
                        out.insert("mapping".into(), mapping);
                    }
                    None => ok = false,
                }
            }
            ok.then_some(Value::Object(out))
        }
        _ => {
            let tags: &[&str] = if webhook {
                &["manual", "schedule", "watch", "webhook"]
            } else {
                &["manual", "schedule", "watch"]
            };
            no_option(z, path, tags, error);
            None
        }
    }
}

/// `AGENT_JOB_TEMPLATE.nullable()`.
fn agent_job_template(z: &mut Zod, value: Option<&Value>, path: &[&str]) -> Option<Value> {
    if value == Some(&Value::Null) {
        return Some(Value::Null);
    }
    let fields = z.object_at(value, path)?;
    let kind = filled_text(
        z,
        fields.get("type"),
        &below(path, "type"),
        "it is the qualified item type every item this job files is, such as developer:story",
    );
    let title = filled_text(
        z,
        fields.get("title"),
        &below(path, "title"),
        "it is the title every item this job files is given; {{date}} and {{job}} are filled in",
    );
    let body = nullable_optional(
        z,
        fields.get("body"),
        &below(path, "body"),
        |z, value, path| z.string(value, path, None, None),
    );
    let mut out = Map::new();
    out.insert("type".into(), kind?);
    out.insert("title".into(), title?);
    if let Some(body) = body {
        out.insert("body".into(), body?);
    }
    Some(Value::Object(out))
}

/// `JOB_CREATE_INPUT` (`create`) or `JOB_UPDATE_INPUT`, by path, with every default filled in.
fn check_job_write(args: &Value, create: bool) -> Result<Value, Vec<String>> {
    let mut z = Zod::paths();
    let Some(fields) = z.object(args) else {
        return Err(z.issues);
    };
    let mut out = Map::new();
    let keep = |out: &mut Map<String, Value>, key: &str, value: Option<Option<Value>>| {
        if let Some(Some(value)) = value {
            out.insert(key.to_owned(), value);
        }
    };
    let optional_string = |z: &mut Zod, key: &str| {
        nullable_optional(z, fields.get(key), &[key], |z, value, path| {
            z.string(value, path, None, None)
        })
    };
    if create {
        let project = optional_string(&mut z, "projectId");
        keep(&mut out, "projectId", project);
        let name = filled_text(&mut z, fields.get("name"), &["name"], JOB_NAME_WHY);
        keep(&mut out, "name", Some(name));
        let trigger = agent_trigger(&mut z, fields.get("trigger"), &["trigger"], false);
        keep(&mut out, "trigger", Some(trigger));
    } else {
        let job = z.string(fields.get("jobId"), &["jobId"], Some(1), None);
        keep(&mut out, "jobId", Some(job));
        let name = fields
            .get("name")
            .map(|name| filled_text(&mut z, Some(name), &["name"], JOB_NAME_WHY));
        keep(&mut out, "name", name);
        let trigger = fields
            .get("trigger")
            .map(|trigger| agent_trigger(&mut z, Some(trigger), &["trigger"], true));
        keep(&mut out, "trigger", trigger);
    }
    let pipeline = optional_string(&mut z, "pipelineId");
    keep(&mut out, "pipelineId", pipeline);
    let template = fields
        .get("template")
        .map(|template| agent_job_template(&mut z, Some(template), &["template"]));
    keep(&mut out, "template", template);
    for (key, min) in [("budgetPerOccurrenceCents", 0), ("maxItemsPerHour", 1)] {
        let number = nullable_optional(&mut z, fields.get(key), &[key], |z, value, path| {
            z.int(value, path, min, None)
        });
        keep(&mut out, key, number);
    }
    let runs_on = fields.get("runsOn").map(|value| match value.as_str() {
        Some("device" | "server") => Some(value.clone()),
        _ => {
            z.issue(
                &["runsOn"],
                "Invalid option: expected one of \"device\"|\"server\"",
            );
            None
        }
    });
    keep(&mut out, "runsOn", runs_on);
    let workspace = optional_string(&mut z, "workspaceId");
    keep(&mut out, "workspaceId", workspace);
    z.done(Value::Object(out))
}

fn check_job_create(args: &Value) -> Result<Value, Vec<String>> {
    check_job_write(args, true)
}

fn check_job_update(args: &Value) -> Result<Value, Vec<String>> {
    check_job_write(args, false)
}

/// `job_create`'s and `job_update`'s `render`: `renderJobSaved(verb, { job: agentJob(job), notice })`.
fn render_job_saved(verb: &str, d: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let job = data.get("job")?;
    let job = if job.is_null() {
        Value::Null
    } else {
        port::agent_job(job.to_value())?
    };
    let mut saved = Map::new();
    saved.insert("job".into(), job);
    let notice = data.get("notice")?;
    if !notice.is_undefined() {
        saved.insert("notice".into(), notice.to_value());
    }
    text(port::render_job_saved(
        verb.to_owned(),
        Value::Object(saved),
    ))
}

/// Their `forAgent`: `{ ...data, job: agentJob(job) }`.
fn job_saved_for_agent(d: &Value) -> Result<Value, String> {
    let mut data = d.clone();
    if let Some(fields) = data.as_object_mut() {
        let job = fields.get("job").cloned().unwrap_or(Value::Null);
        let job = if job.is_null() {
            Value::Null
        } else {
            port::agent_job(job)?
        };
        fields.insert("job".into(), job);
    }
    Ok(data)
}

/// The problem a refused job write answered with, or `"it refused."`.
fn job_problem(d: &Value) -> Result<String, String> {
    let data = Js::of(d);
    let problem = data.get("problem")?;
    Ok(if problem.is_nullish() {
        "it refused.".to_owned()
    } else {
        problem.to_js_string()
    })
}

/// `job_create`'s `channelTool`.
fn job_create_spec() -> Spec {
    Spec::new(
        "jobs:create",
        |d, _| render_job_saved("created", d),
        Some(|d, _| {
            if !Js::of(d).get("job")?.is_null() {
                return Ok(None);
            }
            Ok(Some(format!(
                "Nothing was created: {} Nothing has changed.",
                job_problem(d)?
            )))
        }),
    )
    .input(Input::Parsed(check_job_create))
    .for_agent(job_saved_for_agent)
}

/// `job_update`'s `channelTool`.
fn job_update_spec() -> Spec {
    Spec::new(
        "jobs:update",
        |d, _| render_job_saved("saved", d),
        Some(|d, _| {
            if !Js::of(d).get("job")?.is_null() {
                return Ok(None);
            }
            Ok(Some(format!("Nothing has changed: {}", job_problem(d)?)))
        }),
    )
    .input(Input::Parsed(check_job_update))
    .for_agent(job_saved_for_agent)
}

/// `jobWriteTool(job_create, JOB_CREATE_INPUT, "Nothing was created.")`: refused field by field,
/// then the channel.
fn job_create(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        if let Err(issues) = check_job_create(&args) {
            return Ok(invalid("job_create", " Nothing was created.", issues));
        }
        let spec = job_create_spec();
        let prepared = match super::tools::prepare(&spec, "job_create", args, false)? {
            Ok(prepared) => prepared,
            Err(outcome) => return Ok(outcome),
        };
        let answer = dispatch.call(spec.channel, prepared.payload.clone()).await;
        super::tools::finish(&spec, "job_create", &answer, prepared)
    })
}

/// `editedJobTrigger(standing, edit)`: the trigger a `job_update` saves, or the sentence refusing
/// it. A webhook job keeps its address and signing secret; no job becomes one.
fn edited_job_trigger(standing: &Value, edit: &Value) -> Result<Value, String> {
    let edit_kind = edit["kind"].as_str().unwrap_or_default();
    if standing["kind"] == "webhook" {
        if edit_kind != "webhook" {
            return Err(format!(
                "This is a webhook job, and making it a {edit_kind} job would take away the address and signing secret its sender is configured with, which no tool changes."
            ));
        }
        if let Some(path) = edit.get("path")
            && *path != standing["path"]
        {
            let address = core_webhook_rs::port::webhook_path(
                standing["path"].as_str().unwrap_or_default().to_owned(),
            )?;
            return Err(format!(
                "A webhook's address is not changed over MCP: its sender is configured with {address}, and moving it would stop its events arriving. Leave path out to keep it."
            ));
        }
        if let Some(secret) = edit.get("secret")
            && *secret != standing["secret"]
        {
            return Err("A webhook's signing secret is not changed over MCP: its sender signs every event with it, and replacing it is a person's to do. Leave secret out to keep it.".into());
        }
        return Ok(json!({
            "kind": "webhook",
            "path": standing["path"],
            "secret": standing["secret"],
            "mapping": edit.get("mapping").unwrap_or(&standing["mapping"]),
        }));
    }
    if edit_kind == "webhook" {
        return Err(
            "A job is not made a webhook job over MCP, as job_create does not make one.".into(),
        );
    }
    Ok(edit.clone())
}

/// `jobWriteTool(job_update, JOB_UPDATE_INPUT, "Nothing has changed.", guardedJobUpdate)`: refused
/// field by field; then the job as the list keeps it read, a job it does not keep handed to the
/// command with nothing to change, and a trigger checked against the job as it stands.
fn job_update(dispatch: Rc<Stamping>, args: Value, _: Audience) -> Ran {
    Box::pin(async move {
        if let Err(issues) = check_job_update(&args) {
            return Ok(invalid("job_update", " Nothing has changed.", issues));
        }
        let spec = job_update_spec();
        let prepared = match super::tools::prepare(&spec, "job_update", args, false)? {
            Ok(prepared) => prepared,
            Err(outcome) => return Ok(outcome),
        };
        let request = prepared.payload.clone().unwrap_or(Value::Null);
        let job_id = request["jobId"].clone();
        let standing = dispatch
            .call("jobs:get", Some(json!({ "jobId": job_id })))
            .await;
        if standing["ok"] != Value::Bool(true) {
            return Ok(failed(&standing));
        }
        let job = &standing["data"]["job"];
        let answer = if job.is_null() {
            dispatch
                .call(spec.channel, Some(json!({ "jobId": job_id })))
                .await
        } else if let Some(edit) = request.get("trigger") {
            match edited_job_trigger(&job["trigger"], edit) {
                Err(problem) => json!({ "ok": true, "data": { "job": null, "problem": problem } }),
                Ok(trigger) => {
                    let mut edited = request.clone();
                    edited["trigger"] = trigger;
                    dispatch.call(spec.channel, Some(edited)).await
                }
            }
        } else {
            dispatch.call(spec.channel, prepared.payload.clone()).await
        };
        super::tools::finish(&spec, "job_update", &answer, prepared)
    })
}

// ── Read and written over one channel (M1b) ──────────────────────────

/// The tools M1b answered: a channel each, rendered by `render.ts`' port.
#[allow(clippy::too_many_lines)]
fn read_and_written(canonical: &str) -> Option<Spec> {
    let spec = |channel, render, refusal| Some(Spec::new(channel, render, refusal));
    match canonical {
        // Reads.
        "jira_connections_list" => spec(
            "jiraConnections:list",
            |d, _| text(port::render_jira_connections(d.clone())),
            None,
        ),
        "jira_test" => spec(
            "jira:test",
            |d, _| text(port::render_jira_check(d.clone())),
            None,
        ),
        "jira_fields" => spec(
            "jira:fields",
            |d, _| text(port::render_jira_fields(d.clone())),
            None,
        ),
        "jira_statuses" => spec(
            "jira:statuses",
            |d, _| text(port::render_jira_statuses(d.clone())),
            None,
        ),
        "jira_outbox" => spec(
            "jira:outbox",
            |d, _| text(port::render_jira_outbox(d.clone())),
            None,
        ),
        "forge_detect" => spec(
            "forge:detect",
            |d, _| text(port::render_forge_detection(d.clone())),
            None,
        ),
        "mcp_servers_list" => spec(
            "mcpServers:list",
            |d, _| text(port::render_mcp_servers(d.clone())),
            None,
        ),
        "skills_list" => spec(
            "skills:list",
            |d, _| text(port::render_skills(d.clone())),
            None,
        ),
        "skill_versions_list" => spec(
            "skills:versions",
            |d, _| port::render_skill_versions(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        ),
        "cli_tools_list" => spec(
            "cliTools:list",
            |d, _| text(port::render_cli_tools(d.clone())),
            None,
        ),
        "view_current" => spec(
            "view:current",
            |d, _| text(port::render_current_view(d.clone())),
            None,
        ),
        "projects_list" => spec(
            "projects:list",
            |d, _| text(port::render_projects(d.clone())),
            None,
        ),
        "repositories_list" => spec(
            "repositories:list",
            |d, _| text(port::render_repositories(d.clone())),
            None,
        ),
        "items_list" => spec(
            "items:list",
            |d, _| text(port::render_items(d.clone())),
            None,
        ),
        "items_list_archived" => spec(
            "items:listArchived",
            |d, _| text(port::render_items(d.clone())),
            None,
        ),
        "item_get" => spec(
            "items:getSections",
            |d, r| text(port::render_item(d.clone(), r.clone())),
            None,
        ),
        "inbox_list" => spec(
            "inbox:list",
            |d, _| text(port::render_inbox(d.clone())),
            None,
        ),
        "runs_list" => spec("runs:list", |d, _| text(port::render_runs(d.clone())), None),
        "runs_summary" => spec(
            "runs:summary",
            |d, _| text(port::render_run_summary(d.clone())),
            None,
        ),
        "memories_search" => spec(
            "memory:search",
            |d, _| text(port::render_memory_search(d.clone())),
            None,
        ),
        "memory_get" => spec(
            "memory:get",
            |d, _| port::render_memory_entry(d.clone()),
            Some(|d, _| {
                if Js::of(d).get("ok")?.truthy() {
                    Ok(None)
                } else {
                    value_of(d, "problem")
                }
            }),
        ),
        "memory_consolidations_list" => spec(
            "memory:consolidations",
            |d, _| text(port::render_memory_consolidations(d.clone())),
            None,
        ),
        "engine_status" => spec(
            "engine:status",
            |d, _| text(port::render_engine_status(d.clone())),
            None,
        ),
        "registry_get" => spec(
            "registry:get",
            |d, _| text(port::render_registry(d.clone())),
            None,
        ),
        "agents_list" => spec(
            "agents:listDetailed",
            |d, _| text(port::render_agents(d.clone())),
            None,
        ),
        "pipelines_list" => spec(
            "pipelines:list",
            |d, _| text(port::render_pipelines(d.clone())),
            None,
        ),
        "pipeline_get" => spec(
            "pipelineSteps:list",
            |d, _| text(port::render_pipeline(d.clone())),
            None,
        ),
        "modules_list" => spec(
            "modules:list",
            |d, _| text(port::render_modules(d.clone())),
            None,
        ),
        "module_versions_list" => spec(
            "moduleVersions:list",
            |d, _| port::render_module_versions(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        ),
        "module_version_get" => spec(
            "moduleVersions:get",
            |d, _| port::render_module_version(d.clone()),
            Some(|d, _| {
                if Js::of(d).get("version")?.is_null() {
                    value_of(d, "problem")
                } else {
                    Ok(None)
                }
            }),
        ),
        "module_tests_list" => spec(
            "moduleTests:list",
            |d, _| port::render_module_tests(d.clone()),
            Some(|d, _| value_of(d, "problem")),
        ),
        "settings_read" => spec(
            "settings:get",
            |d, _| text(port::render_settings(d.clone())),
            None,
        ),
        "guardrails_get" => spec(
            "guards:get",
            |d, _| text(port::render_guards(d.clone())),
            None,
        ),
        "workspace_list" => spec(
            "workspaces:list",
            |d, _| text(port::render_workspaces(d.clone())),
            None,
        ),
        "pipeline_validate" => spec(
            "pipeline:validate",
            |d, _| text(port::render_pipeline_problems(d.clone())),
            None,
        ),
        "pipeline_versions" => spec(
            "pipeline:versions",
            |d, _| text(port::render_pipeline_versions(d.clone())),
            None,
        ),
        "pipeline_update_conflict" => spec(
            "pipeline:updateConflict",
            |d, _| port::render_update_conflict(d.clone()),
            Some(|d, _| {
                if Js::of(d).get("conflict")?.is_null() {
                    value_of(d, "problem")
                } else {
                    Ok(None)
                }
            }),
        ),
        // Writes.
        "comment_pin" => spec(
            "comments:setPinned",
            |d, _| text(port::render_comment_pinned(d.clone())),
            Some(|d, _| {
                if Js::of(d).get("found")?.truthy() {
                    Ok(None)
                } else {
                    port::render_comment_pinned(d.clone()).map(Some)
                }
            }),
        ),
        "item_move" => spec(
            "items:move",
            |d, _| text(port::render_moved(d.clone())),
            Some(|d, tool| {
                let data = Js::of(d);
                let problem = data.get("problem")?;
                if problem.is_null() {
                    active_run_refusal("move", tool, data.get("blockedByActiveRun")?.truthy())
                } else {
                    Ok(Some(format!(
                        "{} pipeline_get lists a pipeline's steps and which of them work enters on. Nothing has changed.",
                        problem.to_js_string()
                    )))
                }
            }),
        ),
        "item_decide" => spec(
            "items:decide",
            |d, _| text(port::render_decided(d.clone())),
            Some(|d, _| value_of(d, "problem")),
        ),
        "item_move_to_version" => spec(
            "items:moveToVersion",
            |d, _| text(port::render_moved_to_version(d.clone())),
            Some(|d, _| {
                let data = Js::of(d);
                let problem = data.get("problem")?;
                Ok((!problem.is_null())
                    .then(|| format!("{} Nothing has changed.", problem.to_js_string())))
            }),
        ),
        "item_hold" => spec(
            "items:hold",
            |d, _| text(port::render_held(d.clone())),
            Some(|d, tool| {
                active_run_refusal("hold", tool, Js::of(d).get("blockedByActiveRun")?.truthy())
            }),
        ),
        "item_resume" => spec(
            "items:resume",
            |d, _| text(port::render_resumed(d.clone())),
            Some(|d, tool| {
                active_run_refusal(
                    "resume",
                    tool,
                    Js::of(d).get("blockedByActiveRun")?.truthy(),
                )
            }),
        ),
        "item_archive" => spec(
            "items:setArchived",
            |d, _| text(port::render_archived(d.clone())),
            None,
        ),
        "run_cancel" => spec(
            "runs:cancel",
            |d, _| text(port::render_run_cancelled(d.clone())),
            None,
        ),
        "engine_pause" => spec(
            "engine:pause",
            |d, _| text(port::render_engine_status(d.clone())),
            None,
        ),
        "engine_resume" => spec(
            "engine:resume",
            |d, _| text(port::render_engine_status(d.clone())),
            None,
        ),
        "pipeline_suggest" => spec(
            "pipelines:suggest",
            |d, _| text(port::render_suggested(d.clone())),
            None,
        ),
        "pipeline_move_step_items" => spec(
            "pipeline:moveStepItems",
            |d, _| text(port::render_step_items_moved(d.clone())),
            None,
        ),
        "settings_write" => spec(
            "settings:set",
            |d, _| text(port::render_settings_written(d.clone())),
            None,
        ),
        "memory_consolidate_now" => spec(
            "memory:consolidateNow",
            |d, _| port::render_memory_consolidate_now(d.clone()),
            Some(|d, _| {
                let data = Js::of(d);
                if data.get("outcome")?.is_str("refused") {
                    value_of(d, "message")
                } else {
                    Ok(None)
                }
            }),
        ),
        "workspace_create" => spec(
            "workspaces:create",
            |d, _| text(port::render_workspace_created(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing was attached: ", " Nothing has changed.")),
        ),
        "workspace_update" => spec(
            "workspaces:update",
            |d, _| text(port::render_workspace_updated(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing changed: ", "")),
        ),
        "repository_create" => spec(
            "repositories:create",
            |d, _| text(port::render_repository_created(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing was attached: ", " Nothing has changed.")),
        ),
        "repository_update" => spec(
            "repositories:update",
            |d, _| text(port::render_repository_updated(d.clone())),
            Some(|d, _| unless(d, "ok", "Nothing changed: ", "")),
        ),
        "mcp_server_save" => spec(
            "mcpServers:save",
            |d, _| text(port::render_mcp_server_saved(d.clone())),
            Some(|d, _| unless(d, "saved", "Nothing was saved: ", " Nothing has changed.")),
        ),
        "mcp_server_set_enabled" => spec(
            "mcpServers:setEnabled",
            |d, _| text(port::render_mcp_server_switched(d.clone())),
            Some(|d, _| {
                if Js::of(d).get("server")?.is_null() {
                    problem_sentence(d, "Nothing was switched: ", " Nothing has changed.")
                } else {
                    Ok(None)
                }
            }),
        ),
        "skill_set_locked" => spec(
            "skills:setLocked",
            |d, _| text(port::render_skill_locked(d.clone())),
            Some(|d, _| {
                if Js::of(d).get("skill")?.is_null() {
                    problem_sentence(d, "Nothing was changed: ", " Nothing has changed.")
                } else {
                    Ok(None)
                }
            }),
        ),
        "cli_tool_save" => spec(
            "cliTools:save",
            |d, _| text(port::render_cli_tool_saved(d.clone())),
            Some(|d, _| unless(d, "saved", "Nothing was saved: ", " Nothing has changed.")),
        ),
        // Destructive.
        "item_delete" => spec("items:delete", deleted, Some(not_deleted)),
        _ => None,
    }
}

/// A renderer's string as the text.
#[allow(clippy::needless_pass_by_value)]
fn text(rendered: Result<String, String>) -> Result<Value, String> {
    rendered.map(Value::String)
}

/// `data[key]`, as a refusal reads it: null and undefined are no refusal (`?? null`).
fn value_of(data: &Value, key: &str) -> Result<Option<String>, String> {
    let data = Js::of(data);
    let value = data.get(key)?;
    Ok((!value.is_nullish()).then(|| value.to_js_string()))
}

/// `data[flag] ? null : `${before}${data.problem ?? "it refused."}${after}``.
fn unless(data: &Value, flag: &str, before: &str, after: &str) -> Result<Option<String>, String> {
    if Js::of(data).get(flag)?.truthy() {
        return Ok(None);
    }
    problem_sentence(data, before, after)
}

/// `${before}${data.problem ?? "it refused."}${after}`.
fn problem_sentence(data: &Value, before: &str, after: &str) -> Result<Option<String>, String> {
    let data = Js::of(data);
    let problem = data.get("problem")?;
    let problem = if problem.is_nullish() {
        "it refused.".to_owned()
    } else {
        problem.to_js_string()
    };
    Ok(Some(format!("{before}{problem}{after}")))
}

/// `activeRunRefusal(verb, tool, blocked)`.
fn active_run_refusal(verb: &str, tool: &str, blocked: bool) -> Result<Option<String>, String> {
    if !blocked {
        return Ok(None);
    }
    desktop_supervisor_rs::port::blocked_by_active_run_refusal(
        format!("{verb} the ticket"),
        json!({ "tool": tool }),
    )
    .map(Some)
}

/// `ticket_delete`'s `render`.
fn deleted(d: &Value, _: &Value) -> Result<Value, String> {
    let data = Js::of(d);
    let jira = data.get("jira")?;
    let jira = if jira.is_null() {
        String::new()
    } else {
        let problem = jira.get("problem")?;
        let problem = if problem.is_null() {
            String::new()
        } else {
            format!(" ({})", problem.to_js_string())
        };
        format!(
            " Jira: {}/{} deleted{problem}.",
            jira.get("deleted")?.to_js_string(),
            jira.get("attempted")?.to_js_string()
        )
    };
    let leftover = data.get("leftoverWorktrees")?;
    let leftover = if leftover.get("length")?.to_number() == 0.0 {
        String::new()
    } else {
        let mut entries = Vec::new();
        for entry in leftover.array_for("map", "leftoverWorktrees")? {
            let entry = Js::of(entry);
            entries.push(format!(
                "{} ({})",
                entry.get("path")?.to_js_string(),
                entry.get("problem")?.to_js_string()
            ));
        }
        format!(" Still on disk: {}", entries.join("; "))
    };
    Ok(Value::String(format!(
        "Deleted {} ticket(s).{jira}{leftover}",
        data.get("deletedCount")?.to_js_string()
    )))
}

/// `ticket_delete`'s `refusal`.
fn not_deleted(d: &Value, tool: &str) -> Result<Option<String>, String> {
    let data = Js::of(d);
    if data.get("deleted")?.truthy() {
        return Ok(None);
    }
    if data.get("blockedByUncommittedWork")?.truthy() {
        return Ok(Some(format!(
            "EO did not delete it: a worktree holds uncommitted changes that exist nowhere else. Call {tool} again with discardUncommitted: true only if losing that work is intended. Nothing has changed."
        )));
    }
    if data.get("blockedByActiveRun")?.truthy() {
        return active_run_refusal("delete", tool, true);
    }
    problem_sentence(d, "EO did not delete it: ", " Nothing has changed.")
}
