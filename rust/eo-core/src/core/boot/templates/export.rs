//! `parseExport` and `PipelineExportSchema` as the template history reads them: a shipped
//! version's pack, in the key order zod's parse writes it (each schema's own order, its defaults
//! filled in, keys it does not know dropped, the loose ones' kept after), refused where
//! `parseExport` refuses it.
//!
//! The order matters because the parse is what EO stores: `template_versions.document` is
//! `JSON.stringify` of it, and its digest is the sha256 of that text. So this is checked against
//! what the TypeScript parse makes of every shipped history file
//! (`apps/shell/tests/ported/templates.rs`).
//!
//! There is one reading of the schema: W8 C7's, on R4's zod interpreter
//! ([`crate::core::channels::transfer::document`]), with every refinement `PipelineExportSchema`
//! makes (W8 LB-2 folded B2's own reader into it). A document that reading cannot judge is read
//! as one that does not parse.

use serde_json::Value;

pub use crate::core::channels::transfer::document::PIPELINE_EXPORT_VERSION;
use crate::core::channels::transfer::document::{Parsed, parse_document, safe_parse};

/// `PipelineExportSchema.safeParse(raw).data`, or `None` where the parse fails.
pub fn pipeline_export(raw: &Value) -> Option<Value> {
    safe_parse(raw).flatten()
}

/// `parseExport(JSON.stringify(raw))`'s answer as the history reads it: the document, or why
/// not, in `parseExport`'s words.
pub fn parse_export(raw: &Value) -> Result<Value, String> {
    match parse_document(raw) {
        Parsed::Document(document) => Ok(document),
        Parsed::Refused(reason) => Err(reason),
        Parsed::Unjudged => Err("That file is not a pipeline export EO can read here.".into()),
    }
}
