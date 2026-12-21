use mlua::prelude::*;
use rusqlite::types::Value as SqlValue;

// Bounds for converting a Lua number into an INTEGER parameter without
// saturating: i64::MIN is exactly representable as f64, i64::MAX is not,
// so the upper bound is the first f64 above it (2^63).
const I64_MIN_AS_F64: f64 = -9_223_372_036_854_775_808.0;
const I64_MAX_EXCLUSIVE_AS_F64: f64 = 9_223_372_036_854_775_808.0;

/**
    Converts one Lua value into a SQLite parameter value.

    Supported types are `nil` (NULL), booleans (0 / 1), numbers (INTEGER
    when integral and in range, REAL otherwise), strings (TEXT) and
    buffers (BLOB).
*/
pub(crate) fn lua_to_sql(value: LuaValue) -> LuaResult<SqlValue> {
    Ok(match value {
        LuaValue::Nil => SqlValue::Null,
        LuaValue::Boolean(value) => SqlValue::Integer(if value { 1 } else { 0 }),
        LuaValue::Integer(value) => SqlValue::Integer(value),
        LuaValue::Number(value) => {
            if value.fract() == 0.0 && value >= I64_MIN_AS_F64 && value < I64_MAX_EXCLUSIVE_AS_F64 {
                SqlValue::Integer(value as i64)
            } else {
                SqlValue::Real(value)
            }
        }
        LuaValue::String(value) => {
            let text = value.to_str()?;
            SqlValue::Text((&*text).to_owned())
        }
        LuaValue::Buffer(value) => SqlValue::Blob(value.to_vec()),
        other => {
            return Err(LuaError::runtime(format!(
                "cannot bind a value of type '{}' to SQLite",
                other.type_name()
            )));
        }
    })
}

/**
    Converts one SQLite value into a Lua value.

    INTEGER and REAL become numbers, TEXT becomes a string, BLOB becomes
    a buffer and NULL becomes `nil`.
*/
pub(crate) fn sql_to_lua(lua: &Lua, value: SqlValue) -> LuaResult<LuaValue> {
    Ok(match value {
        SqlValue::Null => LuaValue::Nil,
        SqlValue::Integer(value) => LuaValue::Integer(value),
        SqlValue::Real(value) => LuaValue::Number(value),
        SqlValue::Text(value) => LuaValue::String(lua.create_string(&value)?),
        SqlValue::Blob(value) => LuaValue::Buffer(lua.create_buffer(value)?),
    })
}

/**
    Converts the optional `params` argument of `execute` / `query` into a
    list of SQLite parameter values.

    `nil` means no parameters, an array-like table supplies positional
    parameters (gaps are bound as NULL) and any other value is bound as a
    single parameter. Named parameters are not supported.
*/
pub(crate) fn collect_params(params: Option<LuaValue>) -> LuaResult<Vec<SqlValue>> {
    match params {
        None | Some(LuaValue::Nil) => Ok(Vec::new()),
        Some(LuaValue::Table(table)) => {
            let mut max_index = 0usize;
            for pair in table.pairs::<LuaValue, LuaValue>() {
                let (key, _) = pair?;
                match key {
                    LuaValue::Integer(index) if index > 0 => {
                        max_index = max_index.max(index as usize);
                    }
                    LuaValue::Number(index) if index > 0.0 && index.fract() == 0.0 => {
                        max_index = max_index.max(index as usize);
                    }
                    LuaValue::String(name) => {
                        return Err(LuaError::runtime(format!(
                            "named SQL parameter '{}' is not supported - pass parameters as an array",
                            name.to_string_lossy()
                        )));
                    }
                    _ => {}
                }
            }
            let mut values = Vec::with_capacity(max_index);
            for index in 1..=max_index {
                values.push(lua_to_sql(table.raw_get::<LuaValue>(index)?)?);
            }
            Ok(values)
        }
        Some(value) => Ok(vec![lua_to_sql(value)?]),
    }
}

/**
    Builds one row table, mapping column names to converted values.

    NULL columns are absent from the table, since a Lua table cannot hold
    a `nil` entry.
*/
pub(crate) fn row_to_table(
    lua: &Lua,
    columns: &[String],
    values: Vec<SqlValue>,
) -> LuaResult<LuaTable> {
    let table = lua.create_table_with_capacity(0, columns.len())?;
    for (name, value) in columns.iter().zip(values) {
        table.raw_set(name.as_str(), sql_to_lua(lua, value)?)?;
    }
    Ok(table)
}

/**
    Maps a `rusqlite` error to a Lua error carrying SQLite's own message
    text (for example `no such table: x`).
*/
pub(crate) fn sqlite_error(error: rusqlite::Error) -> LuaError {
    match &error {
        rusqlite::Error::SqliteFailure(_, Some(message)) if !message.is_empty() => {
            LuaError::runtime(message.clone())
        }
        _ => LuaError::runtime(error.to_string()),
    }
}

/**
    The error raised when a database handle has already been closed.
*/
pub(crate) fn closed_error() -> LuaError {
    LuaError::runtime("database is closed")
}
