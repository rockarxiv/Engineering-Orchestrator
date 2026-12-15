//! `gallery/templates.ts` and `gallery/session.ts`: the bundled set read off the disk, the index
//! fetched, the token a card carries, and the cards the gallery last listed.

use std::cell::RefCell;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::core::boot::templates::export::parse_export;
use crate::ported::agents_writes::js_stringify;

/// `BUNDLED_SOURCE`.
pub const BUNDLED_SOURCE: &str = "Bundled with EO";

/// `GALLERY_INDEX_URL`.
pub const GALLERY_INDEX_URL: &str = "https://eo.dev/gallery/index.json";

/// `GALLERY_INDEX_VERSION`.
const GALLERY_INDEX_VERSION: f64 = 1.0;

/// `HELD`: how many tokens the session keeps.
const HELD: usize = 32;

/// `GalleryTemplate`.
#[derive(Debug, Clone)]
pub struct Template {
    pub slug: String,
    pub token: String,
    pub title: String,
    pub description: String,
    pub version: String,
    pub source: String,
    pub bundled: bool,
    /// The parsed document, as `parseExport` answers it.
    pub document: Value,
}

/// `tokenFor(document)`: the first 32 hex digits of the SHA-256 of its `JSON.stringify`.
pub fn token_for(document: &Value) -> String {
    let digest: String = Sha256::digest(js_stringify(document).as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    digest[..32].to_owned()
}

/// `templateOf(text, source, bundled)`: a document that parses and carries a template, or none.
fn template_of(raw: &Value, source: &str, bundled: bool) -> Option<Template> {
    let document = parse_export(raw).ok()?;
    let template = document
        .get("template")
        .filter(|template| template.is_object())?;
    let text = |key: &str| template[key].as_str().unwrap_or_default().to_owned();
    Some(Template {
        slug: text("slug"),
        token: token_for(&document),
        title: text("title"),
        description: text("description"),
        version: text("version"),
        source: if crate::ported::js_trim(source).is_empty() {
            BUNDLED_SOURCE.to_owned()
        } else {
            source.to_owned()
        },
        bundled,
        document,
    })
}

/// `bundledTemplates(directory)`: every `.json` directly in it, by name, that parses.
pub fn bundled_templates(directory: &Path) -> Vec<Template> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".json"))
        .collect();
    // `Array.prototype.sort`: by UTF-16 code units, which for these names is byte order.
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    names
        .iter()
        .filter_map(|name| std::fs::read_to_string(directory.join(name)).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .filter_map(|raw| {
            template_of(&raw, BUNDLED_SOURCE, false).map(|mut found| {
                found.bundled = true;
                found
            })
        })
        .collect()
}

/// `hostOf(url)`.
fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| {
            parsed.host_str().map(|host| match parsed.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            })
        })
        .unwrap_or_else(|| url.to_owned())
}

/// `fetchedTemplates(options)` over the index's body, as `GalleryIndexSchema` reads it: none for
/// an index that is not one, or that is newer than this build reads.
pub fn fetched_templates(url: &str, body: Option<&Value>) -> Vec<Template> {
    let Some(index) = body.and_then(Value::as_object) else {
        return Vec::new();
    };
    let version = index.get("eoGalleryIndex").and_then(Value::as_f64);
    let Some(version) = version.filter(|version| *version > 0.0 && version.fract() == 0.0) else {
        return Vec::new();
    };
    let Some(entries) = index.get("templates").and_then(Value::as_array) else {
        return Vec::new();
    };
    // Every entry is `{ source: string = "", pack: PipelineExport }`, or the index is refused.
    let mut read: Vec<(String, &Value)> = Vec::new();
    for entry in entries {
        let Some(entry) = entry.as_object() else {
            return Vec::new();
        };
        let source = match entry.get("source") {
            None => String::new(),
            Some(Value::String(source)) => source.clone(),
            Some(_) => return Vec::new(),
        };
        let Some(pack) = entry.get("pack") else {
            return Vec::new();
        };
        if crate::core::boot::templates::export::pipeline_export(pack).is_none() {
            return Vec::new();
        }
        read.push((source, pack));
    }
    if version > GALLERY_INDEX_VERSION {
        return Vec::new();
    }
    read.into_iter()
        .filter_map(|(source, pack)| {
            let source = if source.is_empty() {
                host_of(url)
            } else {
                source
            };
            template_of(pack, &source, false)
        })
        .collect()
}

/// `fetchedTemplates`' request: the index's JSON body, or none for any failure, within four
/// seconds.
pub async fn fetch_index(url: String) -> Option<Value> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .ok()?;
    let response = client.get(&url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    serde_json::from_slice(&response.bytes().await.ok()?).ok()
}

/// `listGalleryTemplates(options)`: the bundled set, then each fetched one whose slug the bundled
/// set does not already use.
pub fn listed(bundled: Vec<Template>, fetched: Vec<Template>) -> Vec<Template> {
    let mut templates = bundled;
    let taken: Vec<String> = templates.iter().map(|each| each.slug.clone()).collect();
    templates.extend(
        fetched
            .into_iter()
            .filter(|template| !taken.contains(&template.slug)),
    );
    templates
}

/// `gallery/session.ts`: the cards last listed by slug, and every card listed lately by token.
#[derive(Default)]
pub struct Session {
    shown: RefCell<Vec<Template>>,
    by_token: RefCell<Vec<Template>>,
}

impl Session {
    /// `rememberListed(templates)`.
    pub fn remember(&self, templates: &[Template]) {
        let mut shown: Vec<Template> = Vec::new();
        for template in templates {
            match shown.iter_mut().find(|held| held.slug == template.slug) {
                Some(held) => *held = template.clone(),
                None => shown.push(template.clone()),
            }
        }
        *self.shown.borrow_mut() = shown;
        let mut by_token = self.by_token.borrow_mut();
        for template in templates {
            by_token.retain(|held| held.token != template.token);
            by_token.push(template.clone());
        }
        while by_token.len() > HELD {
            by_token.remove(0);
        }
    }

    /// `listedTemplate(slug)`.
    pub fn listed(&self, slug: &str) -> Option<Template> {
        self.shown
            .borrow()
            .iter()
            .find(|held| held.slug == slug)
            .cloned()
    }

    /// `listedByToken(token)`.
    pub fn by_token(&self, token: &str) -> Option<Template> {
        self.by_token
            .borrow()
            .iter()
            .find(|held| held.token == token)
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_keeps_its_port() {
        assert_eq!(host_of("https://eo.dev/gallery/index.json"), "eo.dev");
        assert_eq!(host_of("http://127.0.0.1:8080/x"), "127.0.0.1:8080");
        assert_eq!(host_of("not a url"), "not a url");
    }

    #[test]
    fn the_session_holds_the_newest_tokens() {
        let session = Session::default();
        let made = |slug: &str, token: &str| Template {
            slug: slug.into(),
            token: token.into(),
            title: String::new(),
            description: String::new(),
            version: String::new(),
            source: String::new(),
            bundled: true,
            document: Value::Null,
        };
        session.remember(&[made("a", "1"), made("b", "2")]);
        session.remember(&[made("a", "3")]);
        assert!(session.listed("b").is_none());
        assert_eq!(
            session.listed("a").map(|found| found.token),
            Some("3".into())
        );
        assert!(session.by_token("1").is_some());
        let many: Vec<Template> = (0..40).map(|n| made("c", &n.to_string())).collect();
        session.remember(&many);
        assert!(session.by_token("1").is_none());
        assert!(session.by_token("39").is_some());
        assert!(session.by_token("8").is_some());
        assert!(session.by_token("7").is_none());
    }
}
