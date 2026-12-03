//! What drizzle and better-sqlite3 make of a row, and of a value bound to a statement.

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, params_from_iter};
use serde_json::Value;

use crate::ported::js;

use super::refuse;

/// Every column of every row a statement answers, raw.
pub(crate) fn all(
    connection: &Connection,
    statement: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Vec<Vec<Sql>>> {
    let mut prepared = connection.prepare_cached(statement)?;
    let count = prepared.column_count();
    let rows = prepared.query_map(params_from_iter(parameters), |row| {
        (0..count).map(|index| row.get::<_, Sql>(index)).collect()
    })?;
    rows.collect()
}

/// The first row a statement answers, raw (drizzle's `.get()`).
pub(crate) fn first(
    connection: &Connection,
    statement: &str,
    parameters: &[Sql],
) -> rusqlite::Result<Option<Vec<Sql>>> {
    let mut prepared = connection.prepare_cached(statement)?;
    let count = prepared.column_count();
    let mut rows = prepared.query(params_from_iter(parameters))?;
    match rows.next()? {
        Some(row) => Ok(Some(
            (0..count)
                .map(|index| row.get::<_, Sql>(index))
                .collect::<rusqlite::Result<_>>()?,
        )),
        None => Ok(None),
    }
}

/// A column as better-sqlite3 hands it to JavaScript, then as JSON writes it.
pub(crate) fn js(value: &Sql) -> Value {
    match value {
        Sql::Null => Value::Null,
        Sql::Integer(integer) => Value::from(*integer),
        Sql::Real(real) => js::number(*real),
        Sql::Text(text) => Value::String(text.clone()),
        Sql::Blob(bytes) => serde_json::json!({ "type": "Buffer", "data": bytes }),
    }
}

/// A `{ mode: "json" }` column as drizzle reads it: `JSON.parse` of the text.
pub(crate) fn json_column(value: &Sql, what: &str) -> rusqlite::Result<Value> {
    match value {
        Sql::Null => Ok(Value::Null),
        Sql::Text(text) => serde_json::from_str(text)
            .map_err(|error| refuse(format!("{what} is not JSON: {error}"))),
        Sql::Integer(integer) => Ok(Value::from(*integer)),
        Sql::Real(real) => Ok(js::number(*real)),
        Sql::Blob(_) => Err(refuse(format!("{what} is not JSON text"))),
    }
}

/// A `{ mode: "boolean" }` column as drizzle reads it: `Number(value) === 1`.
pub(crate) fn boolean(value: &Sql) -> bool {
    match value {
        Sql::Null | Sql::Blob(_) => false,
        other => js::sql_to_number(other.into()) == 1.0,
    }
}

/// A text column's string, where it holds one.
pub(crate) fn text(value: &Sql) -> Option<String> {
    match value {
        Sql::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// A string bound to a statement.
pub(crate) fn bound(text: &str) -> Sql {
    Sql::Text(text.to_owned())
}

/// A JavaScript value bound to a statement as better-sqlite3 binds it: a number as an integer
/// where it is one, else as a real; a boolean as 0 or 1; `null` as NULL; a string as text.
pub(crate) fn bind(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
        Value::Number(number) => number.as_i64().map_or_else(
            || Sql::Real(number.as_f64().unwrap_or(f64::NAN)),
            Sql::Integer,
        ),
        Value::String(text) => Sql::Text(text.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// A value written into a `{ mode: "json" }` column: `JSON.stringify`, or NULL for `null`.
pub(crate) fn json_text(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        other => Sql::Text(crate::ported::agents_writes::js_stringify(other)),
    }
}

/// `(?from, ?from+1, …)` for `count` parameters.
pub(crate) fn marks(from: usize, count: usize) -> String {
    let marks: Vec<String> = (from..from + count)
        .map(|index| format!("?{index}"))
        .collect();
    format!("({})", marks.join(", "))
}
