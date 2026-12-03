//! `gallery/history.ts`: every version of every bundled template (EO-531), read from
//! `<gallery>/history/<slug>/<version>.json`, each through the gate every other door into the
//! build has (`parseExport`). A file that will not parse, or whose path disagrees with what its
//! pack names, is skipped rather than thrown on: this is read at start.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::export::parse_export;

/// `TEMPLATE_HISTORY_VERSION`.
const TEMPLATE_HISTORY_VERSION: f64 = 1.0;

/// One version of one template, as shipped.
#[derive(Debug, Clone)]
pub struct TemplateVersion {
    pub slug: String,
    pub version: String,
    /// What changed in this version and why.
    pub notes: String,
    /// The pack as this version shipped it, parsed (`TemplateDocument`).
    pub document: Value,
}

/// Each template's versions, oldest first, by slug in the order the directory listed them.
#[derive(Debug, Clone, Default)]
pub struct TemplateHistory(pub Vec<(String, Vec<TemplateVersion>)>);

impl TemplateHistory {
    /// `history.get(slug)`.
    pub fn get(&self, slug: &str) -> Option<&[TemplateVersion]> {
        self.0
            .iter()
            .find(|(known, _)| known == slug)
            .map(|(_, versions)| versions.as_slice())
    }

    /// `history.get(slug)?.at(-1)`.
    pub fn newest(&self, slug: &str) -> Option<&TemplateVersion> {
        self.get(slug).and_then(<[TemplateVersion]>::last)
    }

    /// `history.size === 0`.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The history as an older build shipped it: each template's versions up to `last`.
    #[must_use]
    pub fn through(&self, last: &BTreeMap<String, String>) -> Self {
        Self(
            self.0
                .iter()
                .filter_map(|(slug, versions)| {
                    let kept: Vec<TemplateVersion> = versions
                        .iter()
                        .filter(|version| {
                            last.get(slug).is_none_or(|last| {
                                compare_template_versions(&version.version, last)
                                    != Ordering::Greater
                            })
                        })
                        .cloned()
                        .collect();
                    (!kept.is_empty()).then(|| (slug.clone(), kept))
                })
                .collect(),
        )
    }
}

/// `compareTemplateVersions(a, b)`: `a.localeCompare(b, "en", { numeric: true })` as the
/// versions a template writes read it — runs of digits compared as numbers, the rest as text
/// without regard to case.
pub fn compare_template_versions(a: &str, b: &str) -> Ordering {
    let (left, right) = (runs(a), runs(b));
    for (x, y) in left.iter().zip(right.iter()) {
        let order = match (x, y) {
            (Run::Digits(x), Run::Digits(y)) => {
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                x.len().cmp(&y.len()).then_with(|| x.cmp(y))
            }
            (Run::Digits(_), Run::Text(_)) => Ordering::Less,
            (Run::Text(_), Run::Digits(_)) => Ordering::Greater,
            (Run::Text(x), Run::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

enum Run<'a> {
    Digits(&'a str),
    Text(&'a str),
}

fn runs(text: &str) -> Vec<Run<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    while start < bytes.len() {
        let digits = bytes[start].is_ascii_digit();
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() == digits {
            end += 1;
        }
        let run = &text[start..end];
        out.push(if digits {
            Run::Digits(run)
        } else {
            Run::Text(run)
        });
        start = end;
    }
    out
}

/// `loadTemplateHistory(galleryDirectory)`.
pub fn load_template_history(gallery: &Path) -> TemplateHistory {
    let root = gallery.join("history");
    let mut history = Vec::new();
    for slug in listing(&root) {
        let mut versions = Vec::new();
        for name in listing(&root.join(&slug)) {
            if !name.ends_with(".json") {
                continue;
            }
            let Some(version) = read_version(&root.join(&slug).join(&name)) else {
                continue;
            };
            if version.slug != slug || format!("{}.json", version.version) != name {
                continue;
            }
            versions.push(version);
        }
        if versions.is_empty() {
            continue;
        }
        versions.sort_by(|a, b| compare_template_versions(&a.version, &b.version));
        history.push((slug, versions));
    }
    TemplateHistory(history)
}

/// `readVersion(path)`: one history file as a version, or `None` if it is not one.
pub fn read_version(path: &Path) -> Option<TemplateVersion> {
    let text = std::fs::read_to_string(path).ok()?;
    let raw: Value = serde_json::from_str(&text).ok()?;
    version_of(&raw)
}

/// What `readVersion` makes of a parsed file.
pub fn version_of(raw: &Value) -> Option<TemplateVersion> {
    let entry = raw.as_object()?;
    let format = entry.get("eoTemplateHistory")?.as_f64()?;
    if format.fract() != 0.0 || format <= 0.0 || format > TEMPLATE_HISTORY_VERSION {
        return None;
    }
    let notes = entry
        .get("notes")?
        .as_str()
        .filter(|notes| !notes.is_empty())?;
    let document = parse_export(entry.get("pack")?).ok()?;
    let template = document
        .get("template")
        .filter(|template| !template.is_null())?;
    Some(TemplateVersion {
        slug: template.get("slug")?.as_str()?.to_owned(),
        version: template.get("version")?.as_str()?.to_owned(),
        notes: notes.to_owned(),
        document,
    })
}

/// `readdirSync(directory).sort()`, or nothing: names in UTF-16 order.
fn listing(directory: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names
}
