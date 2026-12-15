//! Node's own answers (`fixture.json`, recorded by `fixture.mjs` from Node v22.23.5), held
//! against the ports, every function in both flavours.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::{posix, win32};

#[derive(Deserialize)]
struct Fixture {
    node: String,
    single: Vec<Single>,
    basename: Vec<Basename>,
    join: Vec<Join>,
    resolve: Vec<Resolve>,
    relative: Vec<Relative>,
    env: BTreeMap<String, String>,
    #[serde(rename = "resolveIn")]
    resolve_in: Vec<ResolveIn>,
    #[serde(rename = "relativeIn")]
    relative_in: Vec<RelativeIn>,
}

/// `normalize`, `isAbsolute`, `dirname`, `basename`, `extname`, in that order.
#[derive(Deserialize)]
struct Answers(String, bool, String, String, String);

#[derive(Deserialize)]
struct Single {
    path: String,
    posix: Answers,
    win32: Answers,
}

#[derive(Deserialize)]
struct Basename {
    path: String,
    suffix: String,
    posix: String,
    win32: String,
}

#[derive(Deserialize)]
struct Join {
    args: Vec<String>,
    posix: String,
    win32: String,
}

/// `None` where Node read the working directory to answer.
#[derive(Deserialize)]
struct Resolve {
    args: Vec<String>,
    posix: Option<String>,
    win32: Option<String>,
}

#[derive(Deserialize)]
struct Relative {
    from: String,
    to: String,
    posix: Option<String>,
    win32: Option<String>,
}

#[derive(Deserialize)]
struct ResolveIn {
    cwd: String,
    args: Vec<String>,
    posix: String,
    win32: String,
}

#[derive(Deserialize)]
struct RelativeIn {
    cwd: String,
    from: String,
    to: String,
    posix: String,
    win32: String,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixture.json")).expect("fixture.json parses")
}

/// Every disagreement with Node, so one run shows them all.
#[derive(Default)]
struct Mismatches {
    seen: usize,
    failed: Vec<String>,
}

impl Mismatches {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, call: String, ours: T, node: &T) {
        self.seen += 1;
        if ours != *node {
            self.failed
                .push(format!("{call}: ours {ours:?}, Node {node:?}"));
        }
    }

    fn assert_none(self, at_least: usize) {
        assert!(
            self.failed.is_empty(),
            "{} of {} cases differ from Node:\n{}",
            self.failed.len(),
            self.seen,
            self.failed.join("\n")
        );
        assert!(self.seen >= at_least, "only {} cases ran", self.seen);
    }
}

fn args(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

#[test]
fn the_fixture_is_node_v22_23_5() {
    assert_eq!(fixture().node, "v22.23.5");
}

#[test]
fn normalize_is_absolute_dirname_basename_and_extname_answer_as_node_does() {
    let mut m = Mismatches::default();
    for case in fixture().single {
        let p = case.path.as_str();
        let Answers(normalize, absolute, dirname, basename, extname) = &case.posix;
        m.check(
            format!("posix.normalize({p:?})"),
            posix::normalize(p),
            normalize,
        );
        m.check(
            format!("posix.isAbsolute({p:?})"),
            posix::is_absolute(p),
            absolute,
        );
        m.check(
            format!("posix.dirname({p:?})"),
            posix::dirname(p).to_owned(),
            dirname,
        );
        m.check(
            format!("posix.basename({p:?})"),
            posix::basename(p).to_owned(),
            basename,
        );
        m.check(
            format!("posix.extname({p:?})"),
            posix::extname(p).to_owned(),
            extname,
        );
        let Answers(normalize, absolute, dirname, basename, extname) = &case.win32;
        m.check(
            format!("win32.normalize({p:?})"),
            win32::normalize(p),
            normalize,
        );
        m.check(
            format!("win32.isAbsolute({p:?})"),
            win32::is_absolute(p),
            absolute,
        );
        m.check(
            format!("win32.dirname({p:?})"),
            win32::dirname(p).to_owned(),
            dirname,
        );
        m.check(
            format!("win32.basename({p:?})"),
            win32::basename(p).to_owned(),
            basename,
        );
        m.check(
            format!("win32.extname({p:?})"),
            win32::extname(p).to_owned(),
            extname,
        );
    }
    m.assert_none(1000);
}

#[test]
fn basename_with_a_suffix_answers_as_node_does() {
    let mut m = Mismatches::default();
    for case in fixture().basename {
        let (p, s) = (case.path.as_str(), case.suffix.as_str());
        let ours = posix::basename_with_suffix(p, s).to_owned();
        m.check(format!("posix.basename({p:?}, {s:?})"), ours, &case.posix);
        let ours = win32::basename_with_suffix(p, s).to_owned();
        m.check(format!("win32.basename({p:?}, {s:?})"), ours, &case.win32);
    }
    m.assert_none(1000);
}

#[test]
fn join_answers_as_node_does() {
    let mut m = Mismatches::default();
    for case in fixture().join {
        let a = args(&case.args);
        m.check(format!("posix.join({a:?})"), posix::join(&a), &case.posix);
        m.check(format!("win32.join({a:?})"), win32::join(&a), &case.win32);
    }
    m.assert_none(100);
}

/// Only the cases Node answered without the working directory, so the real functions agree on
/// any machine.
#[test]
fn resolve_and_relative_answer_as_node_does_where_the_working_directory_plays_no_part() {
    let mut m = Mismatches::default();
    let fixture = fixture();
    for case in &fixture.resolve {
        let a = args(&case.args);
        if let Some(node) = &case.posix {
            m.check(format!("posix.resolve({a:?})"), posix::resolve(&a), node);
        }
        if let Some(node) = &case.win32 {
            m.check(format!("win32.resolve({a:?})"), win32::resolve(&a), node);
        }
    }
    for case in &fixture.relative {
        let (from, to) = (case.from.as_str(), case.to.as_str());
        if let Some(node) = &case.posix {
            m.check(
                format!("posix.relative({from:?}, {to:?})"),
                posix::relative(from, to),
                node,
            );
        }
        if let Some(node) = &case.win32 {
            m.check(
                format!("win32.relative({from:?}, {to:?})"),
                win32::relative(from, to),
                node,
            );
        }
    }
    m.assert_none(100);
}

/// Every case again, with Node's `process.cwd()` and its `=X:` drive variables stood in for, as
/// Node answered off Windows.
#[test]
fn resolve_and_relative_answer_as_node_does_from_a_given_working_directory() {
    let mut m = Mismatches::default();
    let fixture = fixture();
    let env = &fixture.env;
    let env_lookup = |name: &str| env.get(name).cloned();
    for case in &fixture.resolve_in {
        let cwd = || case.cwd.clone();
        let process = win32::Process {
            cwd: &cwd,
            env: &env_lookup,
            is_windows: false,
        };
        let a = args(&case.args);
        let call = |flavour: &str| format!("{flavour}.resolve({a:?}) in {:?}", case.cwd);
        m.check(call("posix"), posix::resolve_in(&a, &cwd), &case.posix);
        m.check(call("win32"), win32::resolve_in(&a, &process), &case.win32);
    }
    for case in &fixture.relative_in {
        let cwd = || case.cwd.clone();
        let process = win32::Process {
            cwd: &cwd,
            env: &env_lookup,
            is_windows: false,
        };
        let (from, to) = (case.from.as_str(), case.to.as_str());
        let call =
            |flavour: &str| format!("{flavour}.relative({from:?}, {to:?}) in {:?}", case.cwd);
        m.check(
            call("posix"),
            posix::relative_in(from, to, &cwd),
            &case.posix,
        );
        m.check(
            call("win32"),
            win32::relative_in(from, to, &process),
            &case.win32,
        );
    }
    m.assert_none(1000);
}

#[test]
fn the_separators_are_nodes() {
    assert_eq!((posix::SEP, posix::DELIMITER), ("/", ":"));
    assert_eq!((win32::SEP, win32::DELIMITER), ("\\", ";"));
}

#[test]
fn native_is_the_platforms_flavour() {
    let expected = if cfg!(windows) { "a\\b" } else { "a/b" };
    assert_eq!(super::native::join(&["a", "b"]), expected);
}

/// Off the fixture's inputs: the real working directory is used when nothing is absolute.
#[test]
fn resolve_reads_the_working_directory() {
    let cwd = std::env::current_dir().expect("a working directory");
    let cwd = cwd.to_string_lossy();
    if cfg!(windows) {
        assert_eq!(win32::resolve(&[]), cwd);
    } else {
        assert_eq!(posix::resolve(&[]), cwd);
        assert_eq!(posix::resolve(&["x"]), format!("{cwd}/x"));
        assert_eq!(win32::resolve(&[]), cwd.replace('/', "\\"));
    }
}
