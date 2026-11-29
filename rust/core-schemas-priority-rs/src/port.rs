//! The Rust port of `packages/core/src/schemas/priority.ts`: an item's priority and the names
//! of its common levels (EO-568).
//!
//! `ItemPrioritySchema` is a zod schema the unit exports as a value, not a function, so only
//! `priorityLabel` crosses here.

#![forbid(unsafe_code)]

use eo_js::number_to_string;

/// `PRIORITY_LEVELS`: the named levels, in ascending order.
const PRIORITY_LEVELS: [(f64, &str); 3] = [(0.0, "Normal"), (1.0, "High"), (2.0, "Urgent")];

/// Port of `priorityLabel` (`packages/core/src/schemas/priority.ts:33`).
pub fn priority_label(priority: f64) -> Result<String, String> {
    // `level.value === priority`: `-0` is Normal, NaN is no level.
    Ok(PRIORITY_LEVELS
        .iter()
        .find(|(value, _)| *value == priority)
        .map_or_else(
            || format!("Priority {}", number_to_string(priority)),
            |(_, label)| (*label).to_owned(),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(priority_label(0.0).unwrap(), "Normal");
        assert_eq!(priority_label(-0.0).unwrap(), "Normal");
        assert_eq!(priority_label(2.0).unwrap(), "Urgent");
        assert_eq!(priority_label(3.0).unwrap(), "Priority 3");
        assert_eq!(priority_label(0.5).unwrap(), "Priority 0.5");
        assert_eq!(priority_label(f64::NAN).unwrap(), "Priority NaN");
        assert_eq!(priority_label(1e21).unwrap(), "Priority 1e+21");
    }
}
