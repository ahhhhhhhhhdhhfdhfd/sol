use hyper::{
    HeaderMap, Method,
    header::{HeaderName, HeaderValue},
};

use mlua::prelude::*;

pub fn lua_value_to_method(value: &LuaValue) -> LuaResult<Method> {
    match value {
        LuaValue::Nil => Ok(Method::GET),
        LuaValue::String(str) => {
            let bytes = str.as_bytes().trim_ascii().to_ascii_uppercase();
            Method::from_bytes(&bytes).into_lua_err()
        }
        LuaValue::Buffer(buf) => {
            let bytes = buf.to_vec().trim_ascii().to_ascii_uppercase();
            Method::from_bytes(&bytes).into_lua_err()
        }
        v => Err(LuaError::FromLuaConversionError {
            from: v.type_name(),
            to: "Method".to_string(),
            message: Some(format!(
                "Invalid method - expected string or buffer, got {}",
                v.type_name()
            )),
        }),
    }
}

/**
    Converts a Lua table into a header map.

    Values may be a single string or an array of strings - an array adds one
    header value per entry, preserving order, which matches the multi-value
    header support in the HTTP specification.
*/
pub fn lua_table_to_header_map(table: &LuaTable) -> LuaResult<HeaderMap> {
    let mut headers = HeaderMap::new();

    for pair in table.pairs::<LuaString, LuaValue>() {
        let (key, val) = pair?;
        let key = HeaderName::from_bytes(&key.as_bytes()).into_lua_err()?;
        match val {
            LuaValue::String(val) => {
                let val = HeaderValue::from_bytes(&val.as_bytes()).into_lua_err()?;
                headers.append(key, val);
            }
            LuaValue::Table(values) => {
                for value in values.sequence_values::<LuaString>() {
                    let value = value?;
                    let value = HeaderValue::from_bytes(&value.as_bytes()).into_lua_err()?;
                    headers.append(key.clone(), value);
                }
            }
            other => {
                return Err(LuaError::FromLuaConversionError {
                    from: other.type_name(),
                    to: "HeaderMap".to_string(),
                    message: Some(String::from(
                        "header values must be a string or an array of strings",
                    )),
                });
            }
        }
    }

    Ok(headers)
}
