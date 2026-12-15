//! The Rust port of `apps/desktop/src/main/attachments/`: the refusal for a turn with no
//! directory to upload files from.
//!
//! `lead` is a `RefusalLead` (`string | null`) with a default, so it crosses as a JSON value:
//! `null` (the item channels' lead) and `undefined` (the default lead) read differently.

#![forbid(unsafe_code)]

use eo_js::Js;
use serde_json::Value;

const COMMENT_LEAD: &str = "Nothing was posted";

const NO_DIRECTORY: &str = "this turn runs in no directory, so it has nowhere it may upload files from. A system agent may name only files inside the directory its turn runs in.";

/// Port of `noDirectoryProblem` (`apps/desktop/src/main/attachments/pathUploads.ts:54`).
///
/// The refusal for a turn the administrative host knows no directory for, opened with `lead`.
pub fn no_directory_problem(lead: Value) -> Result<String, String> {
    let lead = Js::of(&lead);
    if lead.is_undefined() {
        return Ok(format!("{COMMENT_LEAD}: {NO_DIRECTORY}"));
    }
    Ok(if lead.is_null() {
        format!("This {}", &NO_DIRECTORY["this ".len()..])
    } else {
        format!("{}: {NO_DIRECTORY}", lead.to_js_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_default_lead_says_nothing_was_posted() {
        let out = no_directory_problem(eo_js::undefined_value());
        assert_eq!(out, Ok(format!("Nothing was posted: {NO_DIRECTORY}")));
    }

    #[test]
    fn a_null_lead_gives_the_reasons_alone() {
        let out = no_directory_problem(Value::Null);
        assert_eq!(
            out,
            Ok("This turn runs in no directory, so it has nowhere it may upload files from. A system agent may name only files inside the directory its turn runs in.".into())
        );
    }

    #[test]
    fn any_other_lead_opens_the_refusal() {
        let out = no_directory_problem(json!("Nothing was changed"));
        assert_eq!(out, Ok(format!("Nothing was changed: {NO_DIRECTORY}")));
        assert_eq!(
            no_directory_problem(json!(3)),
            Ok(format!("3: {NO_DIRECTORY}"))
        );
    }
}
