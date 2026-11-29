//! The Rust port of `packages/core/src/schemas/specShape.ts`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `fieldLabel` (`packages/core/src/schemas/specShape.ts:193`).
pub fn field_label(name: String) -> Result<String, String> {
    let _ = &name;
    unimplemented!("port `fieldLabel` from packages/core/src/schemas/specShape.ts")
}

/// Port of `specFields` (`packages/core/src/schemas/specShape.ts:205`).
pub fn spec_fields(shape: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &shape;
    unimplemented!("port `specFields` from packages/core/src/schemas/specShape.ts")
}

/// Port of `criteriaField` (`packages/core/src/schemas/specShape.ts:224`).
pub fn criteria_field(shape: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &shape;
    unimplemented!("port `criteriaField` from packages/core/src/schemas/specShape.ts")
}

/// Port of `criteriaOfferField` (`packages/core/src/schemas/specShape.ts:229`).
pub fn criteria_offer_field(shape: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &shape;
    unimplemented!("port `criteriaOfferField` from packages/core/src/schemas/specShape.ts")
}

/// Port of `withoutEoKeywords` (`packages/core/src/schemas/specShape.ts:243`).
pub fn without_eo_keywords(property: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &property;
    unimplemented!("port `withoutEoKeywords` from packages/core/src/schemas/specShape.ts")
}

/// Port of `specIssues` (`packages/core/src/schemas/specShape.ts:280`).
pub fn spec_issues(
    shape: serde_json::Value,
    spec: Option<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&shape, &spec);
    unimplemented!("port `specIssues` from packages/core/src/schemas/specShape.ts")
}

/// Port of `typeOwnedSpec` (`packages/core/src/schemas/specShape.ts:319`).
pub fn type_owned_spec(
    shape: serde_json::Value,
    spec: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let _ = (&shape, &spec);
    unimplemented!("port `typeOwnedSpec` from packages/core/src/schemas/specShape.ts")
}

/// Port of `withShapeDefaults` (`packages/core/src/schemas/specShape.ts:341`).
pub fn with_shape_defaults(
    shape: serde_json::Value,
    spec: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&shape, &spec);
    unimplemented!("port `withShapeDefaults` from packages/core/src/schemas/specShape.ts")
}

/// Port of `missingSpecFields` (`packages/core/src/schemas/specShape.ts:359`).
pub fn missing_spec_fields(
    shape: serde_json::Value,
    spec: Option<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&shape, &spec);
    unimplemented!("port `missingSpecFields` from packages/core/src/schemas/specShape.ts")
}

/// Port of `narrowEnvelopeField` (`packages/core/src/schemas/specShape.ts:397`).
pub fn narrow_envelope_field(
    envelope: serde_json::Value,
    declared: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = (&envelope, &declared);
    unimplemented!("port `narrowEnvelopeField` from packages/core/src/schemas/specShape.ts")
}
