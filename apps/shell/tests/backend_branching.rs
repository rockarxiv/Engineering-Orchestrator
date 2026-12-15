//! Invariant 12, as a guard on where a backend may be named, for the Rust core (rust/CORE.md
//! §3.6): *a capability reaches both backends, or names the one it does not*.
//!
//! `apps/desktop/src/main/providers/backendBranching.test.ts` holds every TypeScript line outside
//! the adapters that asks "is this Claude?" to a checked-in allowlist, because every one of the
//! gaps the audit found (ASK-21) either started as such a line or was hidden behind one. This is
//! its twin over the Rust that replaces the TypeScript: `rust/eo-core`, `rust/eo-pack-developer`
//! and `apps/shell/src`. Once Node goes (rust/W8.md L1) the TypeScript test no longer sees the
//! code that runs, and this one does.
//!
//! Code may branch on `"claude"` or `"codex"` inside the core's `providers` module and its
//! `runtimes` module (sign-in included, `runtimes/sign_in.rs`), where a backend's spelling,
//! delivery, installation and sign-in are the whole job. Anywhere else each such line is on
//! [`ALLOWLIST`] with the reason it has to be there, and a new one fails this test until
//! somebody removes the branch or writes down why not. An entry whose line has gone fails too, so
//! the list shrinks with the code rather than behind it.
//!
//! **What counts as branching.** A comparison against the literal (`== "claude"`, `!= "codex"`,
//! either way round, on one line or broken across several, `Some("codex")` and `&"codex"`
//! included), a `match` arm or `if let`/`let … else` pattern holding one (`"claude" =>`,
//! `Some(id @ ("claude" | "codex"))`), `matches!` naming one, `.eq("codex")`, and a membership
//! test that names one — `["codex"].contains(&provider)`, `enabled.contains(&"codex")`,
//! `HashSet::from(["claude"]).contains(..)`, `["claude", "codex"].iter().any(..)`. Read off the
//! syntax tree (`syn`), so a comment is not in it at all, and a string that merely mentions a
//! backend is a string. Inside a macro whose body is not Rust syntax (`json!`), each argument and
//! each `"key": value` value is read as an expression where it is one. Naming a backend is not
//! branching — a key in a table, an argument, a default, a list of the two — and a table keyed by
//! backend is the shape this guard pushes code towards.
//!
//! **What is not scanned.** Tests: `#[cfg(test)]` and `#[test]` items, and files named
//! `tests.rs` or `*_tests.rs`. A fixture that answers differently for each backend describes the
//! two backends; it does not make EO behave differently for them.
//!
//! **How to shrink it.** Delete the branch, then delete the entry, in the same change.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, LineColumn, Span, TokenStream, TokenTree};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, Lit, Pat, Token};

/// The repository's root, from this crate's (`apps/shell`).
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root")
}

/// The trees scanned: the core, the developer pack, and the shell. Repository-relative.
const SCANNED: [&str; 3] = [
    "rust/eo-core/src",
    "rust/eo-pack-developer/src",
    "apps/shell/src",
];

/// Where a backend's id is the subject matter. Repository-relative; a trailing `/` is a directory.
const MAY_BRANCH: [(&str, &str); 2] = [
    (
        "rust/eo-core/src/core/providers/",
        "the provider client and what a dispatch prepares for each backend: its spelling and delivery are the job (`providers/` in the TypeScript)",
    ),
    (
        "rust/eo-core/src/core/runtimes/",
        "installing each backend's CLI, asking it who is signed in, and signing in (`runtimes/` and the sign-in screens in the TypeScript)",
    ),
];

struct Allowed {
    file: &'static str,
    /// Why these lines have to ask which backend it is, and what would let them stop.
    why: &'static str,
    /// The lines, trimmed, exactly as written — by text rather than number, so an edit above one
    /// does not fail the test and an edit *to* one does. A line written twice is listed twice.
    lines: &'static [&'static str],
}

/// Every line outside [`MAY_BRANCH`] that branches on a backend's id, and why. Sorted by file.
const ALLOWLIST: &[Allowed] = &[
    Allowed {
        file: "rust/eo-core/src/core/channels/backends.rs",
        why: "Reasoning effort, which both backends have: Claude says per model whether it is supported and Codex supports it on every model, each with its own levels (`AgentEditor.tsx`'s `effortKeyOf` and the efforts it offers, answered here for the editor).",
        lines: &[
            "\"claude\" => (true, &[\"low\", \"medium\", \"high\", \"xhigh\", \"max\"], true),",
            "\"codex\" => (true, &[\"minimal\", \"low\", \"medium\", \"high\", \"xhigh\"], true),",
        ],
    },
    Allowed {
        file: "rust/eo-core/src/core/channels/backends.rs",
        why: "Both backends list their models live, each asked in its own way — the Codex binary's app-server, the Claude SDK (`handlers.ts`'s `payload.provider === \"codex\"`): one capability, two fetchers, chosen where the channel holds what each needs.",
        lines: &["let codex = provider == \"codex\";"],
    },
    Allowed {
        file: "rust/eo-core/src/core/channels/checks.rs",
        why: "Narrowing a channel's free-form string to the two backends EO manages a runtime for, as `runtimeCommands.ts` does: not a choice between them.",
        lines: &["Some(id @ (\"claude\" | \"codex\")) => Some(id.to_owned()),"],
    },
    Allowed {
        file: "rust/eo-core/src/core/mcp/clients.rs",
        why: "Not an agent backend, as `mcpHost/clients.ts` is not (its TypeScript allowlist entry): these are the *clients* EO's own MCP server can be registered with — Claude Code, Codex, Claude Desktop — where a person's own tool connects to EO, each with its own `mcp add`. The id happens to be spelled the same.",
        lines: &[
            "if id == \"claude-code\" || id == \"codex\" {",
            "if id == \"claude-code\" || id == \"codex\" {",
            "\"codex\" => \"Codex\",",
            "} else if normalised.contains(\"codex\") {",
        ],
    },
    Allowed {
        file: "rust/eo-core/src/core/roles/conversation_view.rs",
        why: "The two backends store reasoning effort under different config keys (`effort`, `reasoningEffort`), each the name its own SDK uses (`conversationView.ts`). Both have the setting; this reads it from where it was saved.",
        lines: &["let effort_key = if provider == \"claude\" {"],
    },
    Allowed {
        file: "rust/eo-core/src/core/supervisor/agent_sandbox.rs",
        why: "The sandbox is the same on both backends and delivered differently (EO-934): Claude takes it as options and Codex as a `permissions` profile, so the plan is worded for the backend that reads it; a backend that is neither (a fake, a demo) has no sandbox to plan.",
        lines: &[
            "if provider == \"claude\" {",
            "if provider != \"claude\" && provider != \"codex\" {",
            "Some(if provider == \"claude\" {",
        ],
    },
    Allowed {
        file: "rust/eo-core/src/core/supervisor/composition.rs",
        why: "The lockdown is the same on both backends and delivered differently (EO-107, EO-378): Codex needs a home of its own made ready before the launch, and a sign-in kept in the OS keyring cannot be carried into one — `engine.ts`'s preparation and the notice a dispatch carries when it could not be done.",
        lines: &["if text(agent, \"provider\") != \"codex\" || inherits_ambient_config(agent) {"],
    },
    Allowed {
        file: "rust/eo-core/src/core/supervisor/consolidator.rs",
        why: "Reasoning effort read from where each backend saves it (`effort`, `reasoningEffort`), for the system agent's consolidation override (EO-578, `effortKeyOf`).",
        lines: &[
            "\"claude\" => field(config, \"effort\"),",
            "\"codex\" => field(config, \"reasoningEffort\"),",
        ],
    },
    Allowed {
        file: "rust/eo-core/src/core/supervisor/plan_usage_reads.rs",
        why: "Plan usage is read for both backends, each from its own source (Claude's `get_usage`, Codex's `account/rateLimits/read`), and only Claude's reading needs the API key EO holds for it (EO-84).",
        lines: &["if provider == \"claude\""],
    },
    Allowed {
        file: "rust/eo-core/src/core/supervisor/side_calls.rs",
        why: "A side call (EO-477) runs on either backend's adapter, built from what each takes — Claude's options, Codex's homes and its one-model catalogue: the composition root of side calls, as `sideCallProviders.ts` is, and the only place outside `providers` that builds either.",
        lines: &[
            "let adapter = if backend == \"claude\" {",
            "if backend != \"codex\" {",
        ],
    },
    Allowed {
        file: "rust/eo-core/src/ported/items.rs",
        why: "Narrowing a free-form provider string to the two backends EO manages a runtime for (`RUNTIMES` is keyed by exactly these), and whether a run's backend can be steered — both can since EO-373, which `fake`, `scripted` and `demo` cannot (`items.ts`).",
        lines: &[
            ".filter(|runtime| *runtime == \"claude\" || *runtime == \"codex\")?;",
            "\"steerable\": provider.as_deref().is_some_and(|provider| provider == \"claude\" || provider == \"codex\"),",
        ],
    },
    Allowed {
        file: "rust/eo-core/src/ported/items_writes.rs",
        why: "Narrowing a free-form provider string to the two backends EO manages a runtime for, as `items.ts` does: `fake`, `scripted` and `demo` have no runtime to name.",
        lines: &[".filter(|runtime| *runtime == \"claude\" || *runtime == \"codex\")?;"],
    },
    Allowed {
        file: "rust/eo-core/src/ported/runs.rs",
        why: "Whether a run's backend can be steered: both can since EO-373, and `fake`, `scripted` and `demo` cannot (`runs.ts`). Not a choice between the two.",
        lines: &[
            "\"steerable\": provider.as_deref().is_some_and(|provider| provider == \"claude\" || provider == \"codex\"),",
        ],
    },
];

// ── The scan ────────────────────────────────────────────────────────

const BACKEND_IDS: [&str; 2] = ["claude", "codex"];

/// Ways of asking whether a value is one of a set, or is one value.
const MEMBERSHIP: [&str; 8] = [
    "contains",
    "contains_key",
    "any",
    "all",
    "find",
    "filter",
    "position",
    "binary_search",
];
const EQUALITY: [&str; 3] = ["eq", "ne", "eq_ignore_ascii_case"];

/// What changes how a value is written and not what it is: `("codex")`, `&"codex"`,
/// `Some("codex")`, `"codex".to_owned()`.
fn bare(expr: &Expr) -> &Expr {
    match expr {
        Expr::Paren(inner) => bare(&inner.expr),
        Expr::Group(inner) => bare(&inner.expr),
        Expr::Reference(inner) => bare(&inner.expr),
        Expr::Cast(inner) => bare(&inner.expr),
        Expr::Call(call) if call.args.len() == 1 && is_wrapper(&call.func) => {
            bare(call.args.first().expect("one argument"))
        }
        Expr::MethodCall(call)
            if call.args.is_empty()
                && ["to_owned", "to_string", "into", "as_str"]
                    .contains(&call.method.to_string().as_str()) =>
        {
            bare(&call.receiver)
        }
        other => other,
    }
}

fn is_wrapper(func: &Expr) -> bool {
    let Expr::Path(path) = func else {
        return false;
    };
    let named: Vec<String> = path
        .path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    matches!(
        named
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice(),
        ["Some"] | ["Ok"] | ["String", "from"] | ["Cow", "from"]
    )
}

/// The literal, when this expression is a backend's id written out.
fn backend_literal(expr: &Expr) -> Option<Span> {
    match bare(expr) {
        Expr::Lit(lit) => match &lit.lit {
            Lit::Str(text) if BACKEND_IDS.contains(&text.value().as_str()) => Some(text.span()),
            _ => None,
        },
        _ => None,
    }
}

/// The list a membership test is asked of, when it names a backend: `[..]`, `&[..]`,
/// `[..].iter()`, `HashSet::from([..])`, `vec![..]`.
fn backend_list(expr: &Expr) -> Option<Span> {
    let inner = bare(expr);
    match inner {
        Expr::Array(array) => array
            .elems
            .iter()
            .any(|element| backend_literal(element).is_some())
            .then(|| inner.span()),
        Expr::MethodCall(call)
            if call.args.is_empty()
                && ["iter", "into_iter", "to_vec"].contains(&call.method.to_string().as_str()) =>
        {
            backend_list(&call.receiver)
        }
        Expr::Call(call) => call
            .args
            .iter()
            .any(|argument| backend_list(argument).is_some())
            .then(|| inner.span()),
        Expr::Macro(mac) if mac.mac.path.is_ident("vec") => {
            let elements = Punctuated::<Expr, Token![,]>::parse_terminated
                .parse2(mac.mac.tokens.clone())
                .ok()?;
            elements
                .iter()
                .any(|element| backend_literal(element).is_some())
                .then(|| inner.span())
        }
        _ => None,
    }
}

/// The backend literals a pattern holds, wherever in it: `"claude"`, `"claude" | "codex"`,
/// `Some("codex")`, `id @ ("claude" | "codex")`.
fn pattern_literals(pat: &Pat, found: &mut Vec<Span>) {
    match pat {
        Pat::Lit(lit) => {
            if let Lit::Str(text) = &lit.lit
                && BACKEND_IDS.contains(&text.value().as_str())
            {
                found.push(text.span());
            }
        }
        Pat::Or(or) => or
            .cases
            .iter()
            .for_each(|case| pattern_literals(case, found)),
        Pat::Paren(paren) => pattern_literals(&paren.pat, found),
        Pat::Reference(reference) => pattern_literals(&reference.pat, found),
        Pat::Ident(ident) => {
            if let Some((_, sub)) = &ident.subpat {
                pattern_literals(sub, found);
            }
        }
        Pat::TupleStruct(tuple) => tuple
            .elems
            .iter()
            .for_each(|elem| pattern_literals(elem, found)),
        Pat::Tuple(tuple) => tuple
            .elems
            .iter()
            .for_each(|elem| pattern_literals(elem, found)),
        Pat::Slice(slice) => slice
            .elems
            .iter()
            .for_each(|elem| pattern_literals(elem, found)),
        Pat::Struct(fields) => fields
            .fields
            .iter()
            .for_each(|field| pattern_literals(&field.pat, found)),
        _ => {}
    }
}

fn is_test_attribute(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        let path = attr.path();
        if path.is_ident("test")
            || path
                .segments
                .last()
                .is_some_and(|last| last.ident == "test")
        {
            return true;
        }
        path.is_ident("cfg")
            && attr
                .meta
                .require_list()
                .is_ok_and(|list| list.tokens.to_string() == "test")
    })
}

/// The spans of every branch on a backend's id, as `(first line, last line)`, 1-based.
#[derive(Default)]
struct Branches {
    spans: BTreeSet<(usize, usize)>,
}

impl Branches {
    fn found(&mut self, from: LineColumn, to: LineColumn) {
        let (first, last) = if (from.line, from.column) <= (to.line, to.column) {
            (from.line, to.line)
        } else {
            (to.line, from.line)
        };
        self.spans.insert((first, last));
    }

    /// A macro's body, read as expressions where it is made of them.
    fn macro_body(&mut self, mac: &syn::Macro) {
        if mac.path.is_ident("matches") {
            let parsed = (|input: syn::parse::ParseStream| {
                let _scrutinee: Expr = input.parse()?;
                let _: Token![,] = input.parse()?;
                let pat = Pat::parse_multi_with_leading_vert(input)?;
                let rest: TokenStream = input.parse()?;
                Ok((pat, rest))
            })
            .parse2(mac.tokens.clone());
            if let Ok((pat, _)) = parsed {
                let mut literals = Vec::new();
                pattern_literals(&pat, &mut literals);
                for literal in literals {
                    self.found(mac.path.span().start(), literal.end());
                }
            }
            return;
        }
        self.tokens(mac.tokens.clone());
    }

    /// A token stream that may not be an expression: each top-level, comma-separated piece read
    /// as one (a `"key": value` piece by its value), and the groups of a piece that is not.
    fn tokens(&mut self, tokens: TokenStream) {
        if let Ok(exprs) = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(tokens.clone()) {
            for expr in &exprs {
                self.visit_expr(expr);
            }
            return;
        }
        let mut pieces: Vec<Vec<TokenTree>> = vec![Vec::new()];
        for tree in tokens {
            match &tree {
                TokenTree::Punct(punct) if punct.as_char() == ',' => pieces.push(Vec::new()),
                _ => pieces.last_mut().expect("a piece").push(tree),
            }
        }
        for piece in pieces {
            let value: Vec<TokenTree> = match piece.as_slice() {
                [TokenTree::Literal(_), TokenTree::Punct(colon), rest @ ..]
                    if colon.as_char() == ':' =>
                {
                    rest.to_vec()
                }
                all => all.to_vec(),
            };
            let stream: TokenStream = value.iter().cloned().collect();
            if let Ok(expr) = syn::parse2::<Expr>(stream) {
                self.visit_expr(&expr);
                continue;
            }
            for tree in value {
                if let TokenTree::Group(group) = tree
                    && group.delimiter() != Delimiter::None
                {
                    self.tokens(group.stream());
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for Branches {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !is_test_attribute(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !is_test_attribute(&item.attrs) {
            syn::visit::visit_item_fn(self, item);
        }
    }
    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if !is_test_attribute(&item.attrs) {
            syn::visit::visit_item_impl(self, item);
        }
    }
    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if !is_test_attribute(&item.attrs) {
            syn::visit::visit_impl_item_fn(self, item);
        }
    }

    fn visit_expr_binary(&mut self, binary: &'ast syn::ExprBinary) {
        if matches!(binary.op, syn::BinOp::Eq(_) | syn::BinOp::Ne(_)) {
            let op = binary.op.span();
            for side in [&*binary.left, &*binary.right] {
                if let Some(literal) = backend_literal(side) {
                    let (from, to) = if literal.start() < op.start() {
                        (literal.start(), op.end())
                    } else {
                        (op.start(), literal.end())
                    };
                    self.found(from, to);
                }
            }
        }
        syn::visit::visit_expr_binary(self, binary);
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        let mut literals = Vec::new();
        pattern_literals(&arm.pat, &mut literals);
        for literal in literals {
            self.found(arm.pat.span().start(), literal.end());
        }
        syn::visit::visit_arm(self, arm);
    }

    fn visit_expr_let(&mut self, expr: &'ast syn::ExprLet) {
        let mut literals = Vec::new();
        pattern_literals(&expr.pat, &mut literals);
        for literal in literals {
            self.found(expr.let_token.span.start(), literal.end());
        }
        syn::visit::visit_expr_let(self, expr);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        let mut literals = Vec::new();
        pattern_literals(&local.pat, &mut literals);
        for literal in literals {
            self.found(local.let_token.span.start(), literal.end());
        }
        syn::visit::visit_local(self, local);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = call.method.to_string();
        if MEMBERSHIP.contains(&method.as_str()) || EQUALITY.contains(&method.as_str()) {
            if MEMBERSHIP.contains(&method.as_str())
                && let Some(list) = backend_list(&call.receiver)
            {
                self.found(list.start(), call.method.span().end());
            }
            if let Some(literal) = call.args.iter().find_map(backend_literal) {
                self.found(call.method.span().start(), literal.end());
            }
        }
        syn::visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.macro_body(mac);
        syn::visit::visit_macro(self, mac);
    }
}

/// The lines of a source that branch on a backend's id — trimmed, in order, repeats kept; a
/// branch broken across lines is those lines joined by a space, and a line holding two branches is
/// one line.
fn branching_lines(source: &str, path: &str) -> Vec<String> {
    if !source.contains("\"claude\"") && !source.contains("\"codex\"") {
        return Vec::new();
    }
    let file =
        syn::parse_file(source).unwrap_or_else(|error| panic!("{path} does not parse: {error}"));
    let mut branches = Branches::default();
    branches.visit_file(&file);
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    branches
        .spans
        .iter()
        .map(|&(first, last)| lines[first - 1..last].join(" "))
        .collect()
}

fn is_test_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name == "tests.rs" || name.ends_with("_tests.rs") || path.contains("/tests/")
}

fn may_branch(path: &str) -> bool {
    MAY_BRANCH.iter().any(|(exempt, _)| {
        if exempt.ends_with('/') {
            path.starts_with(exempt)
        } else {
            path == *exempt
        }
    })
}

struct SourceFile {
    /// Repository-relative.
    path: String,
    source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Line {
    file: String,
    line: String,
}

/// Every branching line in the given files that is not somewhere a backend may be named.
fn branches_outside(files: &[SourceFile]) -> Vec<Line> {
    files
        .iter()
        .filter(|file| !is_test_file(&file.path) && !may_branch(&file.path))
        .flat_map(|file| {
            branching_lines(&file.source, &file.path)
                .into_iter()
                .map(|line| Line {
                    file: file.path.clone(),
                    line,
                })
        })
        .collect()
}

/// The two ways the list and the tree can disagree, counted: the same text twice in a file is two
/// branches, and a list that names it once allows one.
fn disagreements(found: &[Line], allowlist: &[(String, Vec<String>)]) -> (Vec<Line>, Vec<Line>) {
    let mut remaining: BTreeMap<Line, usize> = BTreeMap::new();
    for (file, lines) in allowlist {
        for line in lines {
            *remaining
                .entry(Line {
                    file: file.clone(),
                    line: line.clone(),
                })
                .or_default() += 1;
        }
    }
    let mut unlisted = Vec::new();
    for entry in found {
        match remaining.get_mut(entry) {
            Some(left) if *left > 0 => *left -= 1,
            _ => unlisted.push(entry.clone()),
        }
    }
    let stale = remaining
        .into_iter()
        .flat_map(|(entry, left)| std::iter::repeat_n(entry, left))
        .collect();
    (unlisted, stale)
}

fn listed() -> Vec<(String, Vec<String>)> {
    ALLOWLIST
        .iter()
        .map(|entry| {
            (
                entry.file.to_owned(),
                entry.lines.iter().map(|line| (*line).to_owned()).collect(),
            )
        })
        .collect()
}

fn report(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|Line { file, line }| format!("  {file}: {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn rust_files(directory: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("a directory") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, into);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            into.push(path);
        }
    }
}

/// Everything scanned, read from disk.
fn tree() -> Vec<SourceFile> {
    let root = repo_root();
    let mut paths = Vec::new();
    for scanned in SCANNED {
        rust_files(&root.join(scanned), &mut paths);
    }
    paths.sort();
    paths
        .into_iter()
        .map(|path| SourceFile {
            path: path
                .strip_prefix(&root)
                .expect("under the root")
                .to_string_lossy()
                .replace('\\', "/"),
            source: std::fs::read_to_string(&path).expect("a source"),
        })
        .collect()
}

// ── The guard ───────────────────────────────────────────────────────

#[test]
fn the_guard_scans_the_trees_it_claims_to() {
    let paths: Vec<String> = tree().into_iter().map(|file| file.path).collect();
    for expected in [
        "rust/eo-core/src/core/supervisor/run_supervisor.rs",
        "rust/eo-core/src/ported/items.rs",
        "rust/eo-pack-developer/src/lib.rs",
        "apps/shell/src/lib.rs",
    ] {
        assert!(
            paths.iter().any(|path| path == expected),
            "{expected} is not scanned"
        );
    }
    for (exempt, why) in MAY_BRANCH {
        assert!(
            paths.iter().any(|path| path.starts_with(exempt)),
            "{exempt} is exempt ({why}) and is not in the tree"
        );
    }
}

#[test]
fn nothing_outside_providers_and_runtimes_branches_on_a_backend_unless_the_line_is_on_the_allowlist()
 {
    let (unlisted, _) = disagreements(&branches_outside(&tree()), &listed());
    assert!(
        unlisted.is_empty(),
        "these lines branch on \"claude\" or \"codex\". A capability reaches both backends or names \
         the one it does not (invariant 12): move the difference into the providers module, or add \
         the line to ALLOWLIST in apps/shell/tests/backend_branching.rs with the reason it has to \
         be here:\n{}",
        report(&unlisted)
    );
}

#[test]
fn every_entry_is_still_a_line_in_the_tree() {
    let (_, stale) = disagreements(&branches_outside(&tree()), &listed());
    assert!(
        stale.is_empty(),
        "these entries no longer match a branching line — delete them from ALLOWLIST in the change \
         that removed or rewrote the branch:\n{}",
        report(&stale)
    );
}

#[test]
fn says_why_for_every_entry_and_allows_nothing_exempt_or_in_a_test() {
    for entry in ALLOWLIST {
        assert!(
            entry.why.len() > 60,
            "{} is allowed without a reason",
            entry.file
        );
        assert!(
            !entry.lines.is_empty(),
            "{} has a reason and no line",
            entry.file
        );
        assert!(
            !may_branch(entry.file),
            "{} is exempt and also on the allowlist — one of the two is wrong",
            entry.file
        );
        assert!(
            !is_test_file(entry.file),
            "{} is a test, which this guard does not scan",
            entry.file
        );
    }
    let files: Vec<&str> = ALLOWLIST.iter().map(|entry| entry.file).collect();
    let mut sorted = files.clone();
    sorted.sort_unstable();
    assert_eq!(
        files, sorted,
        "keep ALLOWLIST's files in an order a person can scan"
    );
}

// ── The scan catches what it claims to (proves it is not a tautology) ──

const NEW_FILE: &str = "rust/eo-core/src/core/supervisor/new_thing.rs";

fn lines(body: &str) -> Vec<String> {
    branches_outside(&[SourceFile {
        path: NEW_FILE.into(),
        source: format!("fn f() {{\n{body}\n}}\n"),
    }])
    .into_iter()
    .map(|line| line.line)
    .collect()
}

fn item_lines(source: &str) -> Vec<String> {
    branches_outside(&[SourceFile {
        path: NEW_FILE.into(),
        source: source.into(),
    }])
    .into_iter()
    .map(|line| line.line)
    .collect()
}

#[test]
fn sees_a_comparison_either_way_round_and_a_match_arm() {
    assert_eq!(
        lines("if agent.provider == \"claude\" { steer(); }").len(),
        1
    );
    assert_eq!(lines("if provider != \"codex\" { return; }").len(), 1);
    assert_eq!(lines("let ok = \"codex\" == run.provider;").len(), 1);
    assert_eq!(
        lines("let ok = provider.as_deref() == Some(\"codex\");").len(),
        1
    );
    assert_eq!(
        lines("let ok = provider == &\"codex\".to_owned();").len(),
        1
    );
    assert_eq!(
        lines("match p {\n    \"codex\" => 1,\n    _ => 2,\n};"),
        ["\"codex\" => 1,"]
    );
    assert_eq!(
        lines("match p {\n    Some(id @ (\"claude\" | \"codex\")) => 1,\n    _ => 2,\n};"),
        ["Some(id @ (\"claude\" | \"codex\")) => 1,"]
    );
    assert_eq!(
        lines("if let Some(\"claude\") = provider { return; }").len(),
        1
    );
    assert_eq!(lines("let \"codex\" = provider else { return; };").len(), 1);
    assert_eq!(
        lines("let ok = matches!(provider, \"claude\" | \"fake\");").len(),
        1
    );
    assert_eq!(lines("let ok = provider.eq(\"codex\");").len(), 1);
    assert_eq!(
        lines("let ok = provider.eq_ignore_ascii_case(\"claude\");").len(),
        1
    );
}

#[test]
fn sees_a_comparison_a_formatter_broke_across_lines_as_the_one_expression_it_is() {
    assert_eq!(
        lines("let fetched = if payload.provider\n    ==\n    \"codex\"\n{ a } else { b };"),
        ["== \"codex\""]
    );
    assert_eq!(
        lines("if \"claude\"\n    != agent.provider\n{ return; }"),
        ["if \"claude\" != agent.provider"]
    );
}

#[test]
fn sees_a_membership_test_that_names_a_backend() {
    assert_eq!(
        lines("if [\"codex\"].contains(&provider) { skip(); }").len(),
        1
    );
    assert_eq!(
        lines("if ![\"claude\", \"codex\"].contains(&provider) { return; }").len(),
        1
    );
    assert_eq!(
        lines("let steerable = HashSet::from([\"claude\"]).contains(provider);").len(),
        1
    );
    assert_eq!(
        lines("if enabled.contains(&\"codex\") { offer(); }").len(),
        1
    );
    assert_eq!(
        lines("if managed.contains_key(\"claude\") { return; }").len(),
        1
    );
    assert_eq!(
        lines("let ok = [\"fake\", \"codex\"].iter().any(|id| *id == provider);").len(),
        1
    );
    assert_eq!(
        lines("let ok = vec![\"codex\"].contains(&provider);").len(),
        1
    );
    assert_eq!(
        lines("let priced = [\n    \"codex\",\n].contains(&provider);"),
        ["let priced = [ \"codex\", ].contains(&provider);"]
    );
}

#[test]
fn sees_a_branch_inside_a_macro_and_after_a_comment() {
    assert_eq!(
        lines("let v = json!({ \"steerable\": provider == \"claude\" });").len(),
        1
    );
    assert_eq!(lines("assert!(provider != \"codex\", \"why\");").len(), 1);
    assert_eq!(
        lines("/* explanation */ if provider == \"codex\" { return; }"),
        ["/* explanation */ if provider == \"codex\" { return; }"]
    );
    assert_eq!(
        lines("if provider == /* the app-server one */ \"codex\" { return; }").len(),
        1
    );
}

#[test]
fn counts_a_line_holding_two_branches_once_and_a_line_written_twice_twice() {
    assert_eq!(
        lines("if provider != \"claude\" && provider != \"codex\" { return; }").len(),
        1
    );
    let line = "if provider == \"codex\" {";
    let found = branches_outside(&[SourceFile {
        path: NEW_FILE.into(),
        source: format!("fn f() {{\n{line}\n}}\n{line}\n}}\n}}\n"),
    }]);
    let (unlisted, stale) = disagreements(&found, &[(NEW_FILE.into(), vec![line.into()])]);
    assert_eq!(
        unlisted,
        [Line {
            file: NEW_FILE.into(),
            line: line.into()
        }]
    );
    assert!(stale.is_empty());
}

#[test]
fn does_not_mistake_naming_a_backend_for_branching_on_one() {
    assert!(item_lines("const MANAGED: [&str; 2] = [\"claude\", \"codex\"];").is_empty());
    assert!(lines("for provider in [\"claude\", \"codex\"] { warm(provider); }").is_empty());
    assert!(lines("let spec = runtimes.get(\"codex\");").is_empty());
    assert!(lines("if name.contains(\"codex-mini\") { return small; }").is_empty());
    assert!(lines("let provider = \"claude\";").is_empty());
    assert!(lines("create_provider(json!({ \"provider\": \"codex\" }));").is_empty());
    assert!(lines("// when the provider == \"claude\" the SDK is loaded").is_empty());
    assert!(lines("let x = 1; // provider == \"claude\" was checked here").is_empty());
    assert!(lines("let help = \"use provider == \\\"codex\\\" to filter\";").is_empty());
    assert!(
        item_lines("/// `provider == \"codex\"` used to be checked here\nfn f() {}").is_empty()
    );
    assert!(lines("if id == \"claude-code\" { return manual; }").is_empty());
}

#[test]
fn fails_a_new_line_until_it_is_on_the_allowlist_and_reports_the_entry_when_the_line_goes() {
    let line = "if run.provider == \"codex\" { return skip_budget(); }";
    let found = branches_outside(&[SourceFile {
        path: NEW_FILE.into(),
        source: format!("fn f() {{\n{line}\n}}\n"),
    }]);
    let entry = Line {
        file: NEW_FILE.into(),
        line: line.into(),
    };
    assert_eq!(disagreements(&found, &[]), (vec![entry.clone()], vec![]));
    let allowed = vec![(NEW_FILE.to_owned(), vec![line.to_owned()])];
    assert_eq!(disagreements(&found, &allowed), (vec![], vec![]));
    let gone = branches_outside(&[SourceFile {
        path: NEW_FILE.into(),
        source: "fn f() { budget(); }\n".into(),
    }]);
    assert_eq!(disagreements(&gone, &allowed), (vec![], vec![entry]));
}

#[test]
fn leaves_the_providers_the_runtimes_and_tests_alone() {
    let source = "fn f(provider: &str) { if provider == \"claude\" { return; } }\n";
    for path in [
        "rust/eo-core/src/core/providers/client.rs",
        "rust/eo-core/src/core/runtimes/sign_in.rs",
        "rust/eo-core/src/core/supervisor/tests.rs",
    ] {
        assert!(
            branches_outside(&[SourceFile {
                path: path.into(),
                source: source.into()
            }])
            .is_empty(),
            "{path}"
        );
    }
    let in_a_test_module = "#[cfg(test)]\nmod tests {\n    fn f(p: &str) -> bool { p == \"codex\" }\n}\n#[test]\nfn g() { assert!(p == \"claude\"); }\n";
    assert!(item_lines(in_a_test_module).is_empty());
    // A sibling of the providers module is not the providers module.
    assert_eq!(
        branches_outside(&[SourceFile {
            path: "rust/eo-core/src/core/providers_extra.rs".into(),
            source: source.into()
        }])
        .len(),
        1
    );
}
