//! The EO database, opened read-only, and its rows as `node:sqlite` hands them to JavaScript.
//!
//! `DatabaseSync#prepare(sql).get()` answers an object keyed by column name — a later column of
//! the same name replacing an earlier one — whose values are `null`, a number, a string or a
//! `Uint8Array`; a column the query does not have reads as `undefined`. An integer beyond
//! `Number.MAX_SAFE_INTEGER` is not a number JavaScript can hold, and `node:sqlite` throws for it.
//! The renderers in `service.rs` read these values with JavaScript's rules — truthiness, `===`,
//! template-literal conversion — so what they write is what `eoServer.mjs` writes.

use crate::jsstr::JsStr;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};

const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// A value as a JavaScript renderer sees it.
#[derive(Clone, Debug)]
pub enum Val {
    Undefined,
    Null,
    Num(f64),
    Str(JsStr),
    Bytes(Vec<u8>),
}

/// A query failed — what JavaScript would have thrown, and every caller catches.
#[derive(Debug)]
pub struct DbError;

pub type DbResult<T> = Result<T, DbError>;

impl Val {
    /// `Boolean(value)`.
    pub fn truthy(&self) -> bool {
        match self {
            Val::Undefined | Val::Null => false,
            Val::Num(number) => *number != 0.0 && !number.is_nan(),
            Val::Str(text) => !text.is_empty(),
            Val::Bytes(_) => true,
        }
    }

    pub fn is_nullish(&self) -> bool {
        matches!(self, Val::Undefined | Val::Null)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Val::Null)
    }

    pub fn is_undefined(&self) -> bool {
        matches!(self, Val::Undefined)
    }

    pub fn as_str(&self) -> Option<&JsStr> {
        match self {
            Val::Str(text) => Some(text),
            _ => None,
        }
    }

    pub fn is_str(&self, text: &str) -> bool {
        matches!(self, Val::Str(value) if value.eq_str(text))
    }

    /// `` `${value}` ``.
    pub fn display(&self) -> JsStr {
        match self {
            Val::Undefined => JsStr::from("undefined"),
            Val::Null => JsStr::from("null"),
            Val::Num(number) => JsStr::from(crate::json::number_to_string(*number)),
            Val::Str(text) => text.clone(),
            Val::Bytes(bytes) => JsStr::from(
                bytes
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            ),
        }
    }

    /// An element of `array.join(…)`: as `display`, except that `null` and `undefined` are empty.
    pub fn join_display(&self) -> JsStr {
        if self.is_nullish() {
            JsStr::new()
        } else {
            self.display()
        }
    }

    /// `value ?? fallback`, displayed.
    pub fn or_display(&self, fallback: &str) -> JsStr {
        if self.is_nullish() {
            JsStr::from(fallback)
        } else {
            self.display()
        }
    }

    /// `===`. Two byte arrays are two objects, never the same one.
    pub fn strict_eq(&self, other: &Val) -> bool {
        match (self, other) {
            (Val::Undefined, Val::Undefined) | (Val::Null, Val::Null) => true,
            (Val::Num(left), Val::Num(right)) => left == right,
            (Val::Str(left), Val::Str(right)) => left == right,
            _ => false,
        }
    }

    /// SameValueZero, as a `Map` or a `Set` compares keys.
    pub fn same_value_zero(&self, other: &Val) -> bool {
        match (self, other) {
            (Val::Num(left), Val::Num(right)) => left == right || (left.is_nan() && right.is_nan()),
            _ => self.strict_eq(other),
        }
    }

    /// `String(value)`.
    pub fn to_js_string(&self) -> JsStr {
        self.display()
    }
}

/// One row: its columns in order, a later one of a name shadowing an earlier one.
#[derive(Clone, Debug)]
pub struct Row {
    columns: Vec<(String, Val)>,
}

impl Row {
    pub fn get(&self, name: &str) -> Val {
        self.columns
            .iter()
            .rev()
            .find(|(column, _)| column == name)
            .map_or(Val::Undefined, |(_, value)| value.clone())
    }

    pub fn str(&self, name: &str) -> JsStr {
        self.get(name).display()
    }
}

/// A parameter bound to a statement: a string, or a value read from an earlier row.
pub enum Param<'a> {
    Text(&'a JsStr),
    Value(&'a Val),
}

fn bind(statement: &mut rusqlite::Statement<'_>, params: &[Param<'_>]) -> DbResult<()> {
    for (index, param) in params.iter().enumerate() {
        let at = index + 1;
        let bound = match param {
            // V8 hands SQLite a string as UTF-8, a lone surrogate as U+FFFD.
            Param::Text(text) => statement.raw_bind_parameter(at, text.to_lossy()),
            Param::Value(Val::Str(text)) => statement.raw_bind_parameter(at, text.to_lossy()),
            // `node:sqlite` binds every number as a double, an integral one included.
            Param::Value(Val::Num(number)) => statement.raw_bind_parameter(at, *number),
            Param::Value(Val::Bytes(bytes)) => statement.raw_bind_parameter(at, bytes.as_slice()),
            Param::Value(Val::Null) => statement.raw_bind_parameter(at, rusqlite::types::Null),
            Param::Value(Val::Undefined) => return Err(DbError),
        };
        bound.map_err(|_| DbError)?;
    }
    Ok(())
}

fn read_value(value: ValueRef<'_>) -> DbResult<Val> {
    Ok(match value {
        ValueRef::Null => Val::Null,
        ValueRef::Integer(number) => {
            if !(-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&number) {
                return Err(DbError);
            }
            #[allow(clippy::cast_precision_loss)]
            Val::Num(number as f64)
        }
        ValueRef::Real(number) => Val::Num(number),
        ValueRef::Text(bytes) => Val::Str(JsStr::from(String::from_utf8_lossy(bytes).as_ref())),
        ValueRef::Blob(bytes) => Val::Bytes(bytes.to_vec()),
    })
}

pub struct Db {
    connection: Connection,
}

impl Db {
    /// `new DatabaseSync(path, { readOnly: true })`: nothing is opened for an empty path, and an
    /// open that fails is no database at all.
    pub fn open(path: &str) -> Option<Db> {
        if path.is_empty() || path.contains('\0') {
            return None;
        }
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        // `node:sqlite` waits for no lock (its `timeout` is 0), and reads no double-quoted
        // string as a literal.
        connection
            .busy_timeout(std::time::Duration::from_millis(0))
            .ok()?;
        let _ =
            connection.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DML, false);
        let _ =
            connection.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DDL, false);
        Some(Db { connection })
    }

    /// `db.prepare(sql).all(...params)`.
    pub fn all(&self, sql: &str, params: &[Param<'_>]) -> DbResult<Vec<Row>> {
        let mut statement = self.connection.prepare(sql).map_err(|_| DbError)?;
        bind(&mut statement, params)?;
        let names: Vec<String> = statement.column_names().map(str::to_string).collect();
        let mut rows = statement.raw_query();
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(|_| DbError)? {
            let mut columns = Vec::with_capacity(names.len());
            for (index, name) in names.iter().enumerate() {
                columns.push((
                    name.clone(),
                    read_value(row.get_ref(index).map_err(|_| DbError)?)?,
                ));
            }
            out.push(Row { columns });
        }
        Ok(out)
    }

    /// `db.prepare(sql).get(...params)`.
    pub fn one(&self, sql: &str, params: &[Param<'_>]) -> DbResult<Option<Row>> {
        let mut statement = self.connection.prepare(sql).map_err(|_| DbError)?;
        bind(&mut statement, params)?;
        let names: Vec<String> = statement.column_names().map(str::to_string).collect();
        let mut rows = statement.raw_query();
        let Some(row) = rows.next().map_err(|_| DbError)? else {
            return Ok(None);
        };
        let mut columns = Vec::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            columns.push((
                name.clone(),
                read_value(row.get_ref(index).map_err(|_| DbError)?)?,
            ));
        }
        Ok(Some(Row { columns }))
    }
}
