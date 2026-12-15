//! `testWorkspaceKinds.ts`: a workspace kind for a test that is not about workspaces — prepares a
//! directory it names, lends nothing, checks nothing, releases nothing and produces nothing, and
//! a test overrides exactly the member it is about. Beside the code rather than in a test, as in
//! the TypeScript, because the supervisor's ports' tests (S5 on) will need it too.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::builtins::{ReleaseRequest, WorkspaceKind, nothing_attached};
use super::none_kind::NONE_KIND;
use crate::core::store::Outcome;
use crate::core::unported::Deps;

/// The git kind's slug (`GIT_WORKTREE_KIND`), the default a stand-in answers to.
pub const GIT_WORKTREE_KIND: &str = "git-worktree";

/// Where a stand-in says the run happens, when the test does not say (`/tmp/eo/a-workspace`).
pub const DEFAULT_CWD: &str = "/tmp/eo/a-workspace";

/// What a test's verifier says it checks, where no test is about the words.
const SOMETHING: &str = "something";

/// A verifier without the words (`FakeVerifier`).
pub type FakeVerifier = Box<dyn Fn(Deps<'_>, &Value, &Value) -> Outcome<Value>>;
type Member<T> = Box<dyn Fn(Deps<'_>, &Value) -> Outcome<T>>;
type Attach = Box<dyn Fn(Deps<'_>) -> Outcome<Value>>;
type Release = Box<dyn Fn(Deps<'_>, &ReleaseRequest<'_>) -> Outcome<Value>>;
type Artifacts = Box<dyn Fn(Deps<'_>, &Value, &Value) -> Outcome<Value>>;

/// `FakeWorkspaceKindOptions`: every member optional.
#[derive(Default)]
pub struct FakeWorkspaceKindOptions {
    pub slug: Option<String>,
    /// Where `prepare` says the run happens; ignored when `prepare` is given.
    pub cwd: Option<String>,
    pub prepare: Option<Member<Value>>,
    pub attach: Option<Attach>,
    /// Keyed by action.
    pub verifiers: Option<Vec<(String, FakeVerifier)>>,
    /// A verifier for `implement`; ignored when `verifiers` is given.
    pub verifying: Option<FakeVerifier>,
    pub release: Option<Release>,
    pub artifacts: Option<Artifacts>,
    pub capacity_key_of: Option<Member<Value>>,
}

/// `fakeWorkspaceKind(options)`.
pub struct FakeWorkspaceKind {
    slug: String,
    cwd: String,
    options: FakeWorkspaceKindOptions,
    verifiers: Vec<(String, FakeVerifier)>,
}

/// `{ cwd, kind, workspaceId: item.workspaceId }`, `workspaceId` left out where the item has none.
fn workspace_in(item: &Value, cwd: &str, kind: &str) -> Value {
    let mut workspace = Map::new();
    workspace.insert("cwd".into(), json!(cwd));
    workspace.insert("kind".into(), json!(kind));
    if let Some(id) = item.get("workspaceId") {
        workspace.insert("workspaceId".into(), id.clone());
    }
    json!({ "ok": true, "workspace": workspace })
}

/// `fakeWorkspaceKind(options)`.
pub fn fake_workspace_kind(mut options: FakeWorkspaceKindOptions) -> FakeWorkspaceKind {
    let slug = options
        .slug
        .clone()
        .unwrap_or_else(|| GIT_WORKTREE_KIND.into());
    let cwd = options.cwd.clone().unwrap_or_else(|| DEFAULT_CWD.into());
    let verifiers = match (options.verifiers.take(), options.verifying.take()) {
        (Some(verifiers), _) => verifiers,
        (None, Some(verifying)) => vec![("implement".to_owned(), verifying)],
        (None, None) => Vec::new(),
    };
    FakeWorkspaceKind {
        slug,
        cwd,
        options,
        verifiers,
    }
}

impl WorkspaceKind for FakeWorkspaceKind {
    fn slug(&self) -> String {
        self.slug.clone()
    }

    fn prepare(&self, deps: Deps<'_>, item: &Value) -> Outcome<Value> {
        match &self.options.prepare {
            Some(prepare) => prepare(deps, item),
            None => Ok(workspace_in(item, &self.cwd, &self.slug)),
        }
    }

    fn attach(&self, deps: Deps<'_>) -> Outcome<Value> {
        match &self.options.attach {
            Some(attach) => attach(deps),
            None => Ok(nothing_attached()),
        }
    }

    fn verifier_actions(&self) -> Vec<String> {
        self.verifiers
            .iter()
            .map(|(action, _)| action.clone())
            .collect()
    }

    fn describes(&self, action: &str, _step: &Value) -> Outcome<Option<Vec<String>>> {
        Ok(self
            .verifiers
            .iter()
            .any(|(each, _)| each == action)
            .then(|| vec![SOMETHING.to_owned()]))
    }

    fn verify(
        &self,
        deps: Deps<'_>,
        action: &str,
        item: &Value,
        run: &Value,
    ) -> Outcome<Option<Value>> {
        match self.verifiers.iter().find(|(each, _)| each == action) {
            Some((_, check)) => check(deps, item, run).map(Some),
            None => Ok(None),
        }
    }

    fn release(&self, deps: Deps<'_>, request: &ReleaseRequest<'_>) -> Outcome<Value> {
        match &self.options.release {
            Some(release) => release(deps, request),
            None => Ok(json!({})),
        }
    }

    fn artifacts(&self, deps: Deps<'_>, item: &Value, run: &Value) -> Outcome<Value> {
        match &self.options.artifacts {
            Some(artifacts) => artifacts(deps, item, run),
            None => Ok(json!([])),
        }
    }

    /// The git kind's answer, because this stands in for the git kind: the item's workspace.
    fn capacity_key_of(&self, deps: Deps<'_>, item: &Value) -> Outcome<Value> {
        match &self.options.capacity_key_of {
            Some(capacity_key_of) => capacity_key_of(deps, item),
            None => Ok(item
                .get("workspaceId")
                .cloned()
                .unwrap_or_else(eo_js::undefined_value)),
        }
    }
}

/// The installed kinds keyed by slug, in the order given (`installedKinds`): the first one also
/// answers for `none`, unless one is installed under it.
pub fn installed_kinds(kinds: Vec<Rc<dyn WorkspaceKind>>) -> Vec<(String, Rc<dyn WorkspaceKind>)> {
    let mut installed: Vec<(String, Rc<dyn WorkspaceKind>)> = Vec::new();
    for kind in &kinds {
        let slug = kind.slug();
        match installed.iter_mut().find(|(each, _)| *each == slug) {
            Some((_, slot)) => *slot = Rc::clone(kind),
            None => installed.push((slug, Rc::clone(kind))),
        }
    }
    if let Some(first) = kinds.first()
        && !installed.iter().any(|(slug, _)| slug == NONE_KIND)
    {
        installed.push((NONE_KIND.into(), Rc::clone(first)));
    }
    installed
}

/// `kindsPreparing(cwd)`: one stand-in, and every run works in `cwd`.
pub fn kinds_preparing(cwd: &str) -> Vec<(String, Rc<dyn WorkspaceKind>)> {
    installed_kinds(vec![Rc::new(fake_workspace_kind(
        FakeWorkspaceKindOptions {
            cwd: Some(cwd.to_owned()),
            ..FakeWorkspaceKindOptions::default()
        },
    ))])
}

/// `preparedIn(item, cwd)`: one prepared workspace on the git kind.
pub fn prepared_in(item: &Value, cwd: &str) -> Value {
    workspace_in(item, cwd, GIT_WORKTREE_KIND)
}

/// `preparingAt(cwd)`: the same, as the function a `BuiltinContext` is handed.
pub fn preparing_at(cwd: String) -> impl Fn(&Value, &str) -> Outcome<Value> {
    move |item, _action| Ok(prepared_in(item, &cwd))
}
