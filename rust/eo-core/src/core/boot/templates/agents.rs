//! `gallery/updateAgents.ts`: which agent runs the steps of a kind a template update adds
//! (EO-905). Where one agent of the kind is there, or the person chose one, it is bound; where
//! several are and nobody chose, the person is asked in a message whose answer is the choice
//! (`chooseTemplateAgent`), and the update waits.

use serde_json::{Value, json};

use super::origins::template_board_holders;
use crate::core::repo::agents::list_agents;
use crate::core::repo::pipelines::list_steps_for_pipeline;
use crate::core::repo::settings::{clear_setting, get_setting, set_setting};
use crate::core::store::messages::{
    mark_messages_about_resolved, open_message_about, send_message_here,
};
use crate::core::store::{Outcome, Store, Thrown};

/// `TEMPLATE_AGENT_CHOICE_SOURCE`.
pub const TEMPLATE_AGENT_CHOICE_SOURCE: &str = "template_update_agent_choice";

/// `Installation`: one template's pipelines in one project.
#[derive(Debug, Clone, PartialEq)]
pub struct Installation {
    pub slug: String,
    pub project_id: Value,
}

impl Installation {
    fn project(&self) -> &str {
        self.project_id.as_str().unwrap_or_default()
    }

    fn choice_key(&self, kind: &str) -> String {
        format!(
            "templateUpdate.agentChoice:{}:{}:{kind}",
            self.slug,
            self.project()
        )
    }

    fn options_key(&self, kind: &str) -> String {
        format!(
            "templateUpdate.agentOptions:{}:{}:{kind}",
            self.slug,
            self.project()
        )
    }

    fn subject(&self, kind: &str) -> String {
        format!("{}|{}|{kind}", self.slug, self.project())
    }
}

/// `KindWait`: a kind the update cannot bind yet, and the agents it could be.
#[derive(Debug, Clone)]
pub struct KindWait {
    pub kind: String,
    pub agents: Vec<Value>,
}

/// `bindAddedKinds`'s answer: the kinds bound to an agent, in the order bound, and those waiting.
#[derive(Debug, Default)]
pub struct Binding {
    pub bound: Vec<(String, String)>,
    pub waiting: Vec<KindWait>,
}

impl Binding {
    /// `bound.get(kind)`.
    pub fn get(&self, kind: &str) -> Option<&str> {
        self.bound
            .iter()
            .find(|(held, _)| held == kind)
            .map(|(_, id)| id.as_str())
    }
}

/// `agentChoiceOptions(agents)`: a label for each, told apart by backend, then model, then number.
pub fn agent_choice_options(agents: &[Value]) -> Vec<(String, String)> {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_owned(),
        other => other.to_string(),
    };
    let plain = |agent: &Value| format!("{} ({})", text(&agent["name"]), text(&agent["provider"]));
    let with_model = |agent: &Value| {
        if agent["model"].is_null() {
            plain(agent)
        } else {
            format!(
                "{} ({}, {})",
                text(&agent["name"]),
                text(&agent["provider"]),
                text(&agent["model"])
            )
        }
    };
    let count =
        |labels: &[String], label: &str| labels.iter().filter(|each| *each == label).count();
    let first: Vec<String> = agents.iter().map(plain).collect();
    let second: Vec<String> = agents
        .iter()
        .enumerate()
        .map(|(index, agent)| {
            if count(&first, &first[index]) > 1 {
                with_model(agent)
            } else {
                first[index].clone()
            }
        })
        .collect();
    let mut seen: Vec<(String, usize)> = Vec::new();
    agents
        .iter()
        .enumerate()
        .map(|(index, agent)| {
            let label = second[index].clone();
            let id = text(&agent["id"]);
            if count(&second, &label) == 1 {
                return (label, id);
            }
            let nth = seen
                .iter()
                .find(|(held, _)| *held == label)
                .map_or(0, |(_, nth)| *nth)
                + 1;
            seen.retain(|(held, _)| *held != label);
            seen.push((label.clone(), nth));
            (format!("{label} #{nth}"), id)
        })
        .collect()
}

/// `document.roles.find((entry) => entry.slug === kind)`.
fn role_of<'d>(document: &'d Value, kind: &str) -> Option<&'d Value> {
    document["roles"]
        .as_array()?
        .iter()
        .find(|role| role["slug"].as_str() == Some(kind))
}

/// `adoptKindActions(db, document, kind)`: the role's actions the installation lacks, adopted.
/// Where it lacks none, nothing is done; adopting them is not the core's yet.
fn adopt_kind_actions(store: &Store, document: &Value, kind: &str) -> Outcome<()> {
    let Some(role) = role_of(document, kind) else {
        return Ok(());
    };
    for carried in role["actions"].as_array().into_iter().flatten() {
        let action = carried["action"].as_str().unwrap_or_default();
        if crate::core::roles::pipeline_judgements::get_action_definition(
            store,
            kind.trim(),
            action,
        )?
        .is_none()
        {
            return Err(Thrown(format!(
                "the \"{kind}\" actions this update brings are not defined here, and the core does not adopt them yet"
            )));
        }
    }
    Ok(())
}

/// `bindAddedKinds(db, installation, document, kinds)`.
pub fn bind_added_kinds(
    store: &Store,
    installation: &Installation,
    document: &Value,
    kinds: &[String],
) -> Outcome<Binding> {
    let agents = Value::Array(store.read(list_agents)?);
    let mut running = Vec::new();
    for holder in store.read(|connection| {
        template_board_holders(connection, &installation.slug, &installation.project_id)
    })? {
        running.extend(
            store.read(|connection| list_steps_for_pipeline(connection, &holder.pipeline_id))?,
        );
    }
    let running = Value::Array(running);
    let mut binding = Binding::default();
    let mut unique: Vec<&String> = Vec::new();
    for kind in kinds {
        if !unique.contains(&kind) {
            unique.push(kind);
        }
    }
    for kind in unique {
        adopt_kind_actions(store, document, kind)?;
        let candidates = desktop_stepagents_rs::port::kind_candidates(
            agents.clone(),
            Value::from(kind.as_str()),
            installation.project_id.clone(),
        )
        .map_err(Thrown)?;
        let runs = desktop_stepagents_rs::port::agent_named_for_kind(
            agents.clone(),
            running.clone(),
            Value::from(kind.as_str()),
        )
        .map_err(Thrown)?;
        let chosen = store.read(|connection| {
            get_setting(connection, &installation.choice_key(kind), &Value::from(""))
        })?;
        let agent = runs
            .filter(|runs| {
                candidates
                    .iter()
                    .any(|candidate| candidate["id"] == runs["id"])
            })
            .or_else(|| {
                candidates
                    .iter()
                    .find(|candidate| candidate["id"] == chosen)
                    .cloned()
            })
            .or_else(|| (candidates.len() == 1).then(|| candidates[0].clone()));
        if let Some(agent) = agent {
            binding.bound.push((
                kind.clone(),
                agent["id"].as_str().unwrap_or_default().to_owned(),
            ));
            continue;
        }
        if candidates.len() > 1 {
            binding.waiting.push(KindWait {
                kind: kind.clone(),
                agents: candidates,
            });
            continue;
        }
        if role_of(document, kind).is_some_and(|role| role["prompt"].is_string()) {
            return Err(Thrown(format!(
                "there is no \"{kind}\" agent, and the core does not make one from the template's role yet"
            )));
        }
        binding.waiting.push(KindWait {
            kind: kind.clone(),
            agents: Vec::new(),
        });
    }
    Ok(binding)
}

/// `askForKinds(db, installation, waits, what)`.
pub fn ask_for_kinds(
    store: &Store,
    installation: &Installation,
    waits: &[KindWait],
    title: &str,
    version: &str,
    is_the_record: bool,
    now: i64,
) -> Outcome<()> {
    for wait in waits {
        let subject = installation.subject(&wait.kind);
        if open_message_about(store, TEMPLATE_AGENT_CHOICE_SOURCE, &subject)?.is_some() {
            continue;
        }
        let kind = &wait.kind;
        let adds = format!("The {title} template's {version} update adds \"{kind}\" steps");
        let options = agent_choice_options(&wait.agents);
        let body = if options.is_empty() {
            format!(
                "{adds}, and you have no \"{kind}\" agent, nor a prompt to make one from. Make a \"{kind}\" agent on the Agents screen; EO applies the update the next time it starts."
            )
        } else {
            format!(
                "{adds}, and you have several \"{kind}\" agents. Choose which one those steps run; EO applies the update once you have, and leaves every step you already chose an agent for as it is."
            )
        };
        if options.is_empty() {
            clear_setting(store, &installation.options_key(kind))?;
        } else {
            let listed: Vec<Value> = options
                .iter()
                .map(|(label, agent_id)| json!({ "label": label, "agentId": agent_id }))
                .collect();
            set_setting(
                store,
                &installation.options_key(kind),
                &Value::Array(listed),
            )?;
        }
        let labels = if options.is_empty() {
            Value::Null
        } else {
            Value::Array(
                options
                    .iter()
                    .map(|(label, _)| Value::from(label.as_str()))
                    .collect(),
            )
        };
        send_message_here(
            store,
            &json!({
                "projectId": installation.project_id,
                "source": TEMPLATE_AGENT_CHOICE_SOURCE,
                "subject": subject,
                "body": body,
                "options": labels,
            }),
            is_the_record,
            Some(&json!(now)),
        )?;
    }
    Ok(())
}

/// `settleKinds(db, installation, kinds, now)`.
pub fn settle_kinds(
    store: &Store,
    installation: &Installation,
    kinds: &[String],
    now: i64,
) -> Outcome<()> {
    for kind in kinds {
        mark_messages_about_resolved(
            store,
            TEMPLATE_AGENT_CHOICE_SOURCE,
            &installation.subject(kind),
            Some(&json!(now)),
        )?;
        clear_setting(store, &installation.choice_key(kind))?;
        clear_setting(store, &installation.options_key(kind))?;
    }
    Ok(())
}

/// `chooseTemplateAgent(db, message)`: whether the answer chose an agent the update can bind.
pub fn choose_template_agent(store: &Store, message: &Value) -> Outcome<bool> {
    if message["source"] != TEMPLATE_AGENT_CHOICE_SOURCE
        || message["handledHow"] != "answered"
        || message["answer"].is_null()
    {
        return Ok(false);
    }
    let id = message["id"].as_str().unwrap_or_default();
    let subject = store.read(|connection| {
        Ok(crate::core::store::sql::first(
            connection,
            "SELECT subject FROM messages WHERE messages.id = ?1",
            &[crate::core::store::sql::bound(id)],
        )?
        .and_then(|row| crate::core::store::sql::text(&row[0])))
    })?;
    let subject = subject.unwrap_or_default();
    let mut parts = subject.split('|');
    let (slug, project, kind) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    if slug.is_empty() || kind.is_empty() {
        return Ok(false);
    }
    let installation = Installation {
        slug: slug.to_owned(),
        project_id: if project.is_empty() {
            Value::Null
        } else {
            Value::from(project)
        },
    };
    let offered = store
        .read(|connection| get_setting(connection, &installation.options_key(kind), &json!([])))?;
    let Some(offered) = offered
        .as_array()
        .and_then(|options| {
            options
                .iter()
                .find(|option| option["label"] == message["answer"])
        })
        .cloned()
    else {
        return Ok(false);
    };
    let agents = Value::Array(store.read(list_agents)?);
    let candidates = desktop_stepagents_rs::port::kind_candidates(
        agents,
        Value::from(kind),
        installation.project_id.clone(),
    )
    .map_err(Thrown)?;
    let Some(agent) = candidates
        .iter()
        .find(|candidate| candidate["id"] == offered["agentId"])
    else {
        return Ok(false);
    };
    set_setting(store, &installation.choice_key(kind), &agent["id"])?;
    Ok(true)
}
