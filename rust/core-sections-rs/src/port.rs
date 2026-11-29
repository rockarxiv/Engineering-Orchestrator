//! The Rust port of `packages/core/src/sections.ts`: what an organisation publishes, which
//! writes each published section locks, and the sentences a lock and a publish answer with.
//!
//! A faithful translation: the values are read with JS semantics (`eo_js`), so an input the
//! types never promised answers as the original answers it.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::{Value, json};

// recorded-literal: the constant PUBLISHED_SECTIONS from @eo/core
const PUBLISHED_SECTIONS: [&str; 5] = ["pipelines", "agents", "packs", "connectors", "policy"];

// recorded-literal: the constant SECTION_LOCK_TEXT from @eo/core
const SECTION_LOCK_TEXT: &str = "Steps, routes and prompts are managed by your organisation. Your sign-ins, local folders and personal secrets are yours.";

/// `SECTION_LOCKED_CHANNELS`, in `PUBLISHED_SECTIONS` order.
// recorded-literal: the constant SECTION_LOCKED_CHANNELS from @eo/core
const SECTION_LOCKED_CHANNELS: [&[&str]; 5] = [
    &[
        "pipeline:save",
        "pipelines:create",
        "pipelines:update",
        "pipelines:delete",
        "pipelines:setWebhookUnattended",
        "pipelines:import",
        "gallery:use",
        "modules:save",
        "modules:approve",
        "modules:archive",
        "moduleVersions:restore",
        "scenario:apply",
        "assist:applyChange",
        "assist:approveAndPublish",
        "assist:publishTrial",
    ],
    &[
        "agents:save",
        "agents:customise",
        "agents:archive",
        "agents:delete",
        "agentAttachments:set",
        "roleActions:save",
        "roleActions:delete",
        "pipelines:import",
        "gallery:use",
    ],
    &[
        "gallery:use",
        "pipelines:import",
        "skills:save",
        "skills:setEnabled",
        "skills:archive",
        "skills:restoreVersion",
        "skills:setLocked",
    ],
    &["gallery:use", "pipelines:import"],
    &[],
];

/// `${value}` in a template literal, and `String(value)`.
fn tpl(value: &Js<'_>) -> String {
    value.to_js_string()
}

/// Port of `isPublishedSection` (`packages/core/src/sections.ts:44`).
pub fn is_published_section(value: String) -> Result<bool, String> {
    Ok(PUBLISHED_SECTIONS.contains(&value.as_str()))
}

/// Port of `lockedSectionsFor` (`packages/core/src/sections.ts:416`).
pub fn locked_sections_for(channel: String) -> Result<Vec<String>, String> {
    Ok(PUBLISHED_SECTIONS
        .iter()
        .zip(SECTION_LOCKED_CHANNELS)
        .filter(|(_, channels)| channels.contains(&channel.as_str()))
        .map(|(section, _)| (*section).to_owned())
        .collect())
}

/// Port of `sectionLockedMessage` (`packages/core/src/sections.ts:448`).
pub fn section_locked_message(lock: Value) -> Result<String, String> {
    let lock = Js::of(&lock);
    let published_by = lock.get("publishedBy")?;
    let by = if published_by.is_null() {
        String::new()
    } else {
        format!(" {} published it.", tpl(&published_by))
    };
    let next = if lock.get("section")?.is_str("pipelines") {
        "Tell the person it is managed, and offer to suggest the change instead — a suggestion goes to their administrator to approve or send back. Send it only if they say yes; it is asked in their name."
    } else {
        "Tell the person it is managed and stop — an edit here is your administrator's to make."
    };
    let section = tpl(&lock.get("section")?);
    Ok(format!(
        "The {section} section is managed by your organisation.{by} Nothing has been written. {next}"
    ))
}

/// Port of `sectionLockedLine` (`packages/core/src/sections.ts:477`).
pub fn section_locked_line(lock: Value) -> Result<String, String> {
    let lock = Js::of(&lock);
    let published_by = lock.get("publishedBy")?;
    Ok(if published_by.is_null() {
        SECTION_LOCK_TEXT.to_owned()
    } else {
        format!("{SECTION_LOCK_TEXT} Published by {}.", tpl(&published_by))
    })
}

/// Port of `publishConfirmation` (`packages/core/src/sections.ts:500`).
pub fn publish_confirmation(input: Value) -> Result<String, String> {
    let input = Js::of(&input);
    let one = Js::owned(json!(1));
    if input.get("items")?.strict_eq(&Js::owned(json!(0))) || input.get("finishOn")?.is_null() {
        return Ok("Nothing is in flight. Every desktop takes this version.".into());
    }
    let count = input.get("items")?;
    let single = input.get("items")?.strict_eq(&one);
    let items = format!(
        "{} {} in flight",
        tpl(&count),
        if single { "item" } else { "items" }
    );
    let devices = input.get("devices")?;
    let one_device = input.get("devices")?.strict_eq(&one);
    let devices = format!(
        "across {} {}",
        tpl(&devices),
        if one_device { "desktop" } else { "desktops" }
    );
    let verb = if input.get("items")?.strict_eq(&one) {
        "finishes"
    } else {
        "finish"
    };
    // Port of `versionLabel` (`packages/core/src/pipelineVersions.ts:76`).
    let version = format!("v{}", tpl(&input.get("finishOn")?));
    Ok(format!("{items} {devices} {verb} on {version}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_in_two_sections_names_both_in_order() {
        assert_eq!(
            locked_sections_for("pipelines:import".into()).unwrap(),
            vec!["pipelines", "agents", "packs", "connectors"]
        );
        assert!(
            locked_sections_for("settings:set".into())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn confirmation_counts_what_is_in_flight() {
        let busy = json!({ "items": 1, "devices": 2, "finishOn": 6 });
        assert_eq!(
            publish_confirmation(busy).unwrap(),
            "1 item in flight across 2 desktops finishes on v6."
        );
        let idle = json!({ "items": 0, "devices": 2, "finishOn": 6 });
        assert!(publish_confirmation(idle).unwrap().starts_with("Nothing"));
    }

    #[test]
    fn the_line_names_who_published() {
        let lock = json!({ "locked": true, "section": "agents", "publishedBy": "Dana" });
        assert!(
            section_locked_line(lock.clone())
                .unwrap()
                .ends_with("Published by Dana.")
        );
        assert!(
            section_locked_message(lock)
                .unwrap()
                .contains(" Dana published it.")
        );
    }
}
