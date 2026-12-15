//! Serde helpers shared by the message types.
//!
//! Two concerns live here:
//!
//! * [`string_enum!`] declares an enum over the string literals a field takes in the CLI's
//!   protocol, with an `Other(String)` variant that keeps any value this crate does not know
//!   yet. The CLI adds values faster than any SDK does, so a new one must never fail a parse.
//! * The `lenient_*` deserializers accept a number in whatever JSON form it arrives (integer,
//!   float, or `null`) for fields where a failed parse would be costly: the `result` message
//!   ends a turn, and a turn whose result does not parse never ends.

/// Declares a string-valued enum with a catch-all `Other(String)` variant.
///
/// The generated type serializes as the plain string, compares equal to `&str`, and converts
/// from `&str` and `String` without failing.
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $lit:literal ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )*
            /// A value this version of the crate does not know, kept verbatim.
            Other(String),
        }

        impl $name {
            /// The value as the CLI spells it.
            pub fn as_str(&self) -> &str {
                match self {
                    $( Self::$variant => $lit, )*
                    Self::Other(value) => value.as_str(),
                }
            }

            /// Whether this is a value the crate does not know.
            pub fn is_other(&self) -> bool {
                matches!(self, Self::Other(_))
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                match value {
                    $( $lit => Self::$variant, )*
                    other => Self::Other(other.to_string()),
                }
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                match value.as_str() {
                    $( $lit => Self::$variant, )*
                    _ => Self::Other(value),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.as_str() == other
            }
        }

        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                self.as_str() == *other
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = String::deserialize(deserializer)?;
                Ok(Self::from(value))
            }
        }
    };
}

pub(crate) use string_enum;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

fn number_as_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite() && *f >= 0.0)
                .map(|f| f.round() as u64)
        }),
        _ => None,
    }
}

fn number_as_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite())
                .map(|f| f.round() as i64)
        }),
        _ => None,
    }
}

fn type_error<E: serde::de::Error>(value: &Value, expected: &str) -> E {
    E::custom(format!("expected {expected}, got {value}"))
}

/// A non-negative integer that may arrive as a float or `null` (read as 0).
pub(crate) fn lenient_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(0);
    }
    number_as_u64(&value).ok_or_else(|| type_error(&value, "a number"))
}

/// As [`lenient_u64`], narrowed to `u32` (saturating).
pub(crate) fn lenient_u32<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    lenient_u64(d).map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// An optional non-negative integer that may arrive as a float; `null` is `None`.
pub(crate) fn lenient_opt_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    number_as_u64(&value)
        .map(Some)
        .ok_or_else(|| type_error(&value, "a number"))
}

/// An optional integer that may arrive as a float; `null` is `None`.
pub(crate) fn lenient_opt_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    number_as_i64(&value)
        .map(Some)
        .ok_or_else(|| type_error(&value, "a number"))
}

/// A float that may arrive as `null` (read as 0).
pub(crate) fn lenient_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let value = Value::deserialize(d)?;
    match &value {
        Value::Null => Ok(0.0),
        Value::Number(n) => n.as_f64().ok_or_else(|| type_error(&value, "a number")),
        _ => Err(type_error(&value, "a number")),
    }
}

/// `serde(skip_serializing_if)` helper for required strings that defaulted to empty.
pub(crate) fn is_empty_str(value: &str) -> bool {
    value.is_empty()
}

/// Implements `Serialize` and `Deserialize` for an internally tagged enum derived with
/// `#[serde(remote = "Self")]`, so that only a *string* tag selects a variant.
///
/// Serde's derive also accepts an integer tag as a variant index (`{"type": 7}` would select
/// the eighth variant). The CLI never sends one, but a line that did would be misread rather
/// than passed through, so a value whose tag is not a string goes to `$fallback` instead, as
/// does one the derived impl cannot parse.
macro_rules! string_tagged {
    ($ty:ident, $tag:literal, $fallback:expr) => {
        impl serde::Serialize for $ty {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $ty::serialize(self, serializer)
            }
        }

        impl<'de> serde::Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
                let fallback: fn(serde_json::Value) -> Result<$ty, String> = $fallback;
                let tagged = value.get($tag).is_some_and(serde_json::Value::is_string);
                let parsed = if tagged {
                    $ty::deserialize(&value).ok()
                } else {
                    None
                };
                match parsed {
                    Some(parsed) => Ok(parsed),
                    None => fallback(value).map_err(<D::Error as serde::de::Error>::custom),
                }
            }
        }
    };
}

pub(crate) use string_tagged;
