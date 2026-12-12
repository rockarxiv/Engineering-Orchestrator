//! The Rust port of `packages/core/src/registry/developer.ts`: the developer pack's item types,
//! named with their pack (KAN-129).
//!
//! Only `developerType` crosses: the rest of the file is the pack's registry, which holds
//! functions and stays in TypeScript.

#![forbid(unsafe_code)]

use serde_json::{Value, json};

/// This pack's name, and the namespace its item types are in.
const DEVELOPER_PACK: &str = "developer";

/// Port of `developerType` (`packages/core/src/registry/developer.ts:438`).
pub fn developer_type(slug: String) -> Result<Value, String> {
    Ok(json!({ "packSlug": DEVELOPER_PACK, "slug": slug }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_pack() {
        assert_eq!(
            developer_type("story".into()),
            Ok(json!({ "packSlug": "developer", "slug": "story" }))
        );
        assert_eq!(
            developer_type(String::new()),
            Ok(json!({ "packSlug": "developer", "slug": "" }))
        );
    }
}
