//! `forge/body.ts` and `forge/remote.ts` as the pull request reads them: the gated ports in
//! `desktop-packs-developer-forge-rs` (`buildPullRequestTitle`, `buildPullRequestBody`,
//! `parseRemoteUrl`, `guessForge`), asked with the shapes the TypeScript passes.

use serde_json::{Value, json};

/// `PullRequestFacts`, as `factsFor` builds them: machine-derived, every field.
#[derive(Debug, Clone, Default)]
pub struct PullRequestFacts {
    pub item_key: String,
    pub item_title: String,
    pub branch: String,
    pub base_branch: String,
    pub acceptance_criteria: Vec<String>,
    /// `(name, passed, notChecked)`.
    pub checks: Vec<(String, bool, bool)>,
    pub jira_key: Option<String>,
    pub jira_url: Option<String>,
    pub reference: Option<String>,
}

impl PullRequestFacts {
    /// The facts as the TypeScript's object holds them.
    pub fn to_value(&self) -> Value {
        let checks: Vec<Value> = self
            .checks
            .iter()
            .map(|(name, passed, not_checked)| {
                let mut check = json!({ "name": name, "passed": passed });
                if *not_checked {
                    check["notChecked"] = json!(true);
                }
                check
            })
            .collect();
        json!({
            "itemKey": self.item_key,
            "itemTitle": self.item_title,
            "branch": self.branch,
            "baseBranch": self.base_branch,
            "acceptanceCriteria": self.acceptance_criteria,
            "checks": checks,
            "jiraKey": self.jira_key,
            "jiraUrl": self.jira_url,
            "reference": self.reference,
        })
    }
}

/// `buildPullRequestTitle(facts)`.
pub fn title(facts: &PullRequestFacts) -> String {
    desktop_packs_developer_forge_rs::port::build_pull_request_title(facts.to_value())
        .unwrap_or_else(|_| facts.item_key.clone())
}

/// `PullRequestBody`.
pub struct PullRequestBody {
    pub text: String,
    /// True when no agent wrote the prose.
    pub fallback: bool,
}

/// `buildPullRequestBody({ agentBody, template, implementSummary, itemBody, facts })`.
pub fn body(
    agent_body: Option<&str>,
    template: Option<&str>,
    implement_summary: Option<&str>,
    item_body: Option<&str>,
    facts: &PullRequestFacts,
) -> PullRequestBody {
    let built = desktop_packs_developer_forge_rs::port::build_pull_request_body(json!({
        "agentBody": agent_body,
        "template": template,
        "implementSummary": implement_summary,
        "itemBody": item_body,
        "facts": facts.to_value(),
    }))
    .unwrap_or(Value::Null);
    let text = match &built["text"] {
        Value::String(text) => text.clone(),
        other => desktop_packs_developer_forge_rs::js::string_units(other)
            .map(|units| String::from_utf16_lossy(&units))
            .unwrap_or_default(),
    };
    PullRequestBody {
        text,
        fallback: built["fallback"] != false,
    }
}

/// `parseRemoteUrl(url)?.host`.
pub fn remote_host(url: &str) -> Option<String> {
    let parsed = desktop_packs_developer_forge_rs::port::parse_remote_url(url.to_owned()).ok()?;
    parsed["host"].as_str().map(str::to_owned)
}

/// `guessForge(host)`.
pub fn guess_forge(host: &str) -> Option<String> {
    desktop_packs_developer_forge_rs::port::guess_forge(host.to_owned())
        .ok()?
        .as_str()
        .map(str::to_owned)
}
