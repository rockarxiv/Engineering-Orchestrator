//! The core builds without any pack installed (invariant 13, rust/W8.md K1): `eo-core`'s
//! dependencies on pack crates are held to [`ALLOWED`], a checked-in list in which every entry
//! names the W8 slice it leaves in.
//!
//! The Rust twin of `apps/desktop/src/main/packs/importAllowlist.test.ts`, and the same bargain:
//! the set may not grow by accident, and an entry that no longer names a dependency fails too, so
//! the slice that removes the dependency removes the entry with it. When the list is empty,
//! `cargo build -p eo-core` (CI's shell job) is the whole of the rule.
//!
//! The dependencies are `cargo metadata`'s resolve, every kind (normal, build, dev) on every
//! target, followed through other crates: a pack crate reached through a pure port is as much a
//! dependency as one named in `Cargo.toml`. A port included by `#[path]` (as `core/record/gated.rs`
//! includes four) never shows up in the resolve, so the core's sources are read for those too.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// A pack crate the core may still depend on, and when it stops.
struct Allowed {
    krate: &'static str,
    /// The W8 slice that removes the dependency, and this entry with it.
    leaves: &'static str,
    why: &'static str,
}

const ALLOWED: &[Allowed] = &[Allowed {
    krate: "desktop-packs-developer-jira-rs",
    leaves: "P4",
    why: "W2's Jira pull and sender (`core/outbound/client.rs`, `core/outbound/pull.rs`) use the \
          gated port of the pack's pure Jira functions; P4 moves them into `eo-pack-developer` as \
          a loop contribution",
}];

/// Whether a crate is a pack's: a pack crate in Rust (`eo-pack-*`), a port of a pack's
/// TypeScript (`desktop-packs-*`, from `apps/desktop/src/main/packs/<pack>/`), or a port of a
/// pack's registry contribution (`core-registry-<pack>-rs`, from `packages/core/src/registry/`,
/// whose `core.ts` and `index.ts` are the core's own).
fn is_pack(name: &str) -> bool {
    const CORE_REGISTRY: [&str; 2] = ["core-registry-core-rs", "core-registry-index-rs"];
    name.starts_with("eo-pack-")
        || name.starts_with("desktop-packs-")
        || (name.starts_with("core-registry-") && !CORE_REGISTRY.contains(&name))
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn metadata() -> Value {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--manifest-path",
        ])
        .arg(manifest_dir().join("Cargo.toml"))
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata answers JSON")
}

/// Every pack crate `eo-core` reaches, each with the chain of crates it is reached through.
fn reached_packs(metadata: &Value) -> BTreeMap<String, Vec<String>> {
    let packages = metadata["packages"].as_array().expect("packages");
    let name_of: BTreeMap<&str, &str> = packages
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package["name"].as_str()?)))
        .collect();
    let own_manifest = manifest_dir().join("Cargo.toml");
    let core = packages
        .iter()
        .find(|package| {
            package["manifest_path"]
                .as_str()
                .is_some_and(|path| Path::new(path) == own_manifest)
        })
        .and_then(|package| package["id"].as_str())
        .expect("eo-core is in the metadata");
    let nodes: BTreeMap<&str, Vec<&str>> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("a resolve")
        .iter()
        .filter_map(|node| {
            let deps = node["deps"]
                .as_array()?
                .iter()
                .filter_map(|dep| dep["pkg"].as_str())
                .collect();
            Some((node["id"].as_str()?, deps))
        })
        .collect();

    let mut chains: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    chains.insert(core, vec!["eo-core".to_owned()]);
    let mut queue = VecDeque::from([core]);
    while let Some(id) = queue.pop_front() {
        let chain = chains[id].clone();
        for &dep in nodes.get(id).map(Vec::as_slice).unwrap_or_default() {
            if chains.contains_key(dep) {
                continue;
            }
            let mut next = chain.clone();
            next.push(name_of.get(dep).copied().unwrap_or(dep).to_owned());
            chains.insert(dep, next);
            queue.push_back(dep);
        }
    }
    chains
        .into_iter()
        .filter_map(|(id, chain)| {
            let name = name_of.get(id)?;
            is_pack(name).then(|| ((*name).to_owned(), chain))
        })
        .collect()
}

/// Every `#[path = "…"]` in the core's sources that reaches into a pack crate, as
/// `file: path`.
fn path_includes_of_packs() -> Vec<String> {
    let src = manifest_dir().join("src");
    let mut found = Vec::new();
    let mut folders = vec![src.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)
            .expect("a source folder")
            .flatten()
        {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            for line in text.lines() {
                let Some(rest) = line.trim_start().strip_prefix("#[path = \"") else {
                    continue;
                };
                let included = rest.split('"').next().unwrap_or_default();
                if included.split('/').any(is_pack) {
                    let file = path.strip_prefix(&src).unwrap_or(&path).display();
                    found.push(format!("src/{file}: {included}"));
                }
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_core_depends_on_no_pack_crate_but_the_listed() {
    let reached = reached_packs(&metadata());
    let allowed: BTreeSet<&str> = ALLOWED.iter().map(|entry| entry.krate).collect();
    let unlisted: Vec<String> = reached
        .iter()
        .filter(|(name, _)| !allowed.contains(name.as_str()))
        .map(|(_, chain)| chain.join(" → "))
        .collect();
    assert!(
        unlisted.is_empty(),
        "eo-core depends on a pack crate the allowlist does not name (invariant 13: the core \
         builds without any pack; the pack's code goes in rust/eo-pack-developer):\n  {}",
        unlisted.join("\n  ")
    );
}

#[test]
fn every_listed_pack_crate_is_still_a_dependency() {
    let reached = reached_packs(&metadata());
    let stale: Vec<String> = ALLOWED
        .iter()
        .filter(|entry| !reached.contains_key(entry.krate))
        .map(|entry| {
            format!(
                "{} (leaves in {}: {})",
                entry.krate, entry.leaves, entry.why
            )
        })
        .collect();
    assert!(
        stale.is_empty(),
        "the allowlist names a pack crate eo-core no longer depends on; delete its entry:\n  {}",
        stale.join("\n  ")
    );
}

#[test]
fn every_entry_names_the_slice_it_leaves_in() {
    for entry in ALLOWED {
        assert!(is_pack(entry.krate), "{} is not a pack crate", entry.krate);
        assert!(
            !entry.leaves.is_empty() && !entry.why.is_empty(),
            "{} names no slice and no reason",
            entry.krate
        );
    }
}

#[test]
fn the_core_includes_no_pack_source_by_path() {
    assert_eq!(path_includes_of_packs(), Vec::<String>::new());
}
