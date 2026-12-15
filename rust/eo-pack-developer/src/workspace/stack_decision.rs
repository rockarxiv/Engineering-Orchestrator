//! `workspace/stackDecision.ts` (EO-10, KAN-42, EO-780; rust/W8.md P1b): where a dependent
//! story's branch is cut from, and a person's answer to that question, read. The pure resolver is
//! `rust/desktop-packs-developer-workspace-rs`' gated port, taken as it is; what is here is how the
//! git kind calls it.

use serde_json::{Value, json};

use desktop_packs_developer_workspace_rs::port;

/// `stacksOn(item, dependency, wait)`: whether the edge's rule stacks `item` on `dependency`.
pub fn stacks_on(item: &Value, dependency: &Value, wait: &str) -> Result<bool, String> {
    port::stacks_on(item.clone(), dependency.clone(), Some(json!(wait)))
}

/// `resolveStackTarget(item, dependencies, answer)`: a `StackTargetDecision`.
pub fn resolve_stack_target(
    item: &Value,
    dependencies: &[Value],
    answer: Option<&Value>,
) -> Result<Value, String> {
    port::resolve_stack_target(item.clone(), dependencies.to_vec(), answer.cloned())
}

/// `readStackAnswer(text, choices)`: a `StackAnswer`, or null for a reply that says nothing.
pub fn read_stack_answer(text: &str, choices: &[Value]) -> Result<Value, String> {
    port::read_stack_answer(text.to_owned(), choices.to_vec())
}

/// `namesItem(text, item)`: the item's EO key, linked Jira key or branch, whole and in any case.
pub fn names_item(text: &str, item: &Value) -> bool {
    let candidate = eo_core::ported::js_trim(text).to_lowercase();
    let git = super::state::git_state_of(item);
    let names = [
        item["key"].as_str().map(str::to_owned),
        super::state::jira_state_of(item).0,
        super::state::git_text(&git, "branch"),
    ];
    names
        .iter()
        .flatten()
        .any(|name| name.to_lowercase() == candidate)
}

/// `dependencyClosure(edges, itemId)` (`@eo/engine`'s `dag.ts`): every item `item_id` depends on,
/// directly or through another, as a set.
pub fn dependency_closure(edges: &[(String, String)], item_id: &str) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut queue = vec![item_id.to_owned()];
    while let Some(at) = queue.pop() {
        for (from, to) in edges {
            if *from == at && to != item_id && !seen.contains(to) {
                seen.push(to.clone());
                queue.push(to.clone());
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closure_follows_every_hop_once() {
        let edges = [
            ("c".to_owned(), "b".to_owned()),
            ("b".to_owned(), "a".to_owned()),
            ("a".to_owned(), "c".to_owned()),
        ];
        let mut closure = dependency_closure(&edges, "c");
        closure.sort();
        assert_eq!(closure, ["a", "b"]);
    }

    #[test]
    fn an_item_is_named_by_its_key_jira_key_or_branch() {
        let item = json!({ "key": "EO-3", "extensions": { "git": { "branch": "eo/EO-3" }, "jira": { "key": "J-9" } } });
        assert!(names_item(" eo-3 ", &item));
        assert!(names_item("j-9", &item));
        assert!(names_item("EO/eo-3", &item));
        assert!(!names_item("EO-32", &item));
    }
}
