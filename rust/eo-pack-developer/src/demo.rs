//! `demoScriptFor` (`apps/desktop/src/main/providers/demo.ts`, KAN-34, EO-313): the route an
//! unconfigured EO's demo provider takes for an assembled context, and what it answers there,
//! which names this pack's item types (rust/W8.md C4b). The provider around it — its threads, its
//! pause, resume and fork — is the core's (`eo_core::core::providers::demo`), which asks this as
//! `call pack.demo.script`.
//!
//! Parity: `apps/desktop/src/main/shell/ported.backends.test.ts` records `demoScriptFor` for a set
//! of contexts (`demoScripts`), replayed by `apps/shell/tests/ported/backends.rs`.

use serde_json::{Value, json};

/// `PREVIEW_TASK_NOTE` (`preview.ts`): what an assembled context carries on a preview.
const PREVIEW_TASK_NOTE: &str = concat!(
    "**This item is a preview.** Nothing here reaches anybody: no message is sent, no file is written outside ",
    "this run's own empty directory, and nothing is charged. Answer as you would for real work — the point is to ",
    "show what the pipeline does — but treat every side effect as something you describe rather than perform."
);

/// `DEMO_LIMIT_REACHED`: why the demo stops, in the words of the person who has to act on it.
pub const DEMO_LIMIT_REACHED: &str = concat!(
    "No coding agent is configured, so there is nobody to write this.\n\n",
    "EO's built-in agents are placeholders. They can take a feature in and decompose it — which is what got you this far — ",
    "but implementing needs a real backend. Open **Agents**, point the implementer at Claude or Codex, and this story will be picked up."
);

/// `developerType(slug).slug`.
fn developer_slug(slug: &str) -> Value {
    core_registry_developer_rs::port::developer_type(slug.to_owned())
        .map_or(Value::Null, |named| named["slug"].clone())
}

/// `contextIsPreview(context)`.
fn is_preview(context: &str) -> bool {
    context.contains(PREVIEW_TASK_NOTE)
}

/// `itemFacingContext(context)`: the context cut at `## Dependencies`.
fn item_facing(context: &str) -> &str {
    context
        .find("## Dependencies")
        .map_or(context, |cut| &context[..cut])
}

/// `/\bbug\b/i`: `bug` in any case, with no word character (`[A-Za-z0-9_]`) on either side.
fn says_bug(text: &str) -> bool {
    let bytes = text.as_bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    (0..bytes.len().saturating_sub(2)).any(|at| {
        bytes[at..at + 3].eq_ignore_ascii_case(b"bug")
            && (at == 0 || !word(bytes[at - 1]))
            && bytes.get(at + 3).is_none_or(|next| !word(*next))
    })
}

/// The smallest results the real schemas accept, wrapped in `outcome` as a real provider returns
/// them under constrained generation (KAN-29).
fn intake() -> Value {
    json!({ "outcome": {
        "type": developer_slug("feature"),
        "ready": true,
        "understanding": "A placeholder agent read this ticket. Configure a real backend in Agents to have it understood properly.",
        "decisions": [],
    } })
}

fn bug_intake() -> Value {
    json!({ "outcome": {
        "type": developer_slug("bug"),
        "ready": true,
        "title": "Placeholder bug — configure a real agent for a real report",
        "body": "EO's built-in agents are placeholders, so this has not actually been investigated. Point the product owner at a real backend in **Agents** and describe it again.",
        "steps_to_reproduce": "Not investigated — configure a real backend.",
        "expected": "Not investigated — configure a real backend.",
        "actual": "Not investigated — configure a real backend.",
        "environment": "Not investigated — configure a real backend.",
    } })
}

fn refine() -> Value {
    json!({ "outcome": {
        "children": [{
            "type": developer_slug("story"),
            "title": "Placeholder story — configure a real agent for a real plan",
            "body": "EO's built-in agents are placeholders, so this is not a decomposition of your feature. Point the product owner at a real backend in **Agents** and refine again.",
            "acceptance_criteria": ["A real agent has replaced this placeholder plan"],
            "depends_on": [],
            "touches": [],
        }],
    } })
}

fn review() -> Value {
    json!({ "outcome": {
        "verdict": "approve",
        "feedback": "A placeholder agent cannot review code. Configure a real backend in Agents.",
    } })
}

fn preview_implement() -> Value {
    json!({ "outcome": {
        "branch": "none — a preview cuts no branch",
        "summary": "Nothing was implemented: this is a preview, so no code was written and no branch was cut.",
        "files_changed": [],
        "tests_run": false,
        "handoff": "This step ran as a preview. A real implementer would have written the change here and handed over what the reviewer needs to know; nothing was written, and the item moved on so the rest of the pipeline can be seen.",
    } })
}

fn preview() -> Value {
    json!({ "outcome": {
        "summary": "Nothing was done: this is a preview, so this step reported what it would have produced and moved on.",
    } })
}

/// `demoScriptFor(context)`: `{ index, result, throwMessage }` — the route's place in
/// `demoRoutes()` and its result, or `-1` and the refusal.
pub fn script(context: &str) -> Value {
    let routes: [(bool, fn() -> Value); 6] = [
        (
            context.contains("\"intake\" action") && says_bug(item_facing(context)),
            bug_intake,
        ),
        (context.contains("\"intake\" action"), intake),
        (context.contains("\"refine\" action"), refine),
        (context.contains("\"review\" action"), review),
        (
            is_preview(context) && context.contains("\"implement\" action"),
            preview_implement,
        ),
        (is_preview(context), preview),
    ];
    match routes.iter().position(|(taken, _)| *taken) {
        Some(index) => {
            json!({ "index": index, "result": (routes[index].1)(), "throwMessage": null })
        }
        None => json!({ "index": -1, "result": null, "throwMessage": DEMO_LIMIT_REACHED }),
    }
}
