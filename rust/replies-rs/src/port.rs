//! The Rust port of `packages/engine/src/replies.ts`: reading what a person actually typed.

#![forbid(unsafe_code)]

use eo_js::is_js_whitespace;

/// Port of `unwrapAnswer` (`packages/engine/src/replies.ts:25`).
///
/// `text.trim().replace(/^[`'"]+/, "").replace(/[`'".,!]+$/, "").trim()`.
pub fn unwrap_answer(text: String) -> Result<String, String> {
    let trimmed = text.trim_matches(is_js_whitespace);
    let unquoted = trimmed.trim_start_matches(['`', '\'', '"']);
    let unpunctuated = unquoted.trim_end_matches(['`', '\'', '"', '.', ',', '!']);
    Ok(unpunctuated.trim_matches(is_js_whitespace).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unwrap(s: &str) -> String {
        unwrap_answer(s.to_owned()).unwrap()
    }

    #[test]
    fn strips_wrapping() {
        assert_eq!(unwrap("  `feature/x`. "), "feature/x");
        assert_eq!(unwrap("\"yes!\""), "yes");
        assert_eq!(unwrap("\u{FEFF}bom"), "bom");
        assert_eq!(unwrap(".leading"), ".leading");
    }

    #[test]
    fn trims_again_after_unwrapping() {
        assert_eq!(unwrap("' a '"), "a");
        assert_eq!(unwrap("``"), "");
        assert_eq!(unwrap(""), "");
    }
}
