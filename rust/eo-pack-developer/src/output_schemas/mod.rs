//! The developer pack's output schemas as data (rust/W8.md R4): `SCHEMAS_BY_ACTION`
//! (`packages/core/src/registry/developer.ts`), each with the document `toJsonSchema()` hands a
//! provider and, where the core can read it, the zod schema walked into the parts it reads
//! (`eo_core::core::output_schemas::zod`). `schemas.json` is written from the TypeScript by
//! `apps/desktop/src/main/shell/ported.outputSchemas.test.ts` and held to it byte for byte, so a
//! change to a zod schema fails that test until the file is written again. The assistant's and a
//! scenario chat's schemas carry refinements and a preprocess the core does not read, and the
//! decomposition's zod is never the one a result is held to (`refineOutputSchemaFor` composes
//! it from the project's types), so each is written with no zod and Node reads its results.

use std::sync::LazyLock;

use eo_core::core::output_schemas::{PackSchema, pack_schemas};

static SCHEMAS: LazyLock<Vec<PackSchema>> = LazyLock::new(|| {
    pack_schemas(include_str!("schemas.json"))
        .unwrap_or_else(|error| panic!("the developer pack's schemas.json: {error}"))
});

/// The schemas, read once.
pub fn schemas() -> &'static [PackSchema] {
    &SCHEMAS
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_schema_reads() {
        let schemas = super::schemas();
        assert!(
            schemas
                .iter()
                .any(|schema| schema.action == "implement" && schema.zod.is_some())
        );
        assert!(
            schemas
                .iter()
                .any(|schema| schema.action == "assist" && schema.zod.is_none())
        );
    }
}
