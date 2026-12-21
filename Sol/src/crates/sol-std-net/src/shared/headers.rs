use hyper::{
    HeaderMap,
    header::{CONTENT_ENCODING, CONTENT_LENGTH, HeaderName},
};

use mlua::prelude::*;

pub fn create_user_agent_header(lua: &Lua) -> LuaResult<String> {
    let version_global = lua
        .globals()
        .get::<LuaString>("_VERSION")
        .expect("Missing _VERSION global");

    let version_global_str = version_global
        .to_str()
        .context("Invalid utf8 found in _VERSION global")?;

    let (package_name, full_version) = version_global_str.split_once(' ').unwrap();

    Ok(format!("{}/{}", package_name.to_lowercase(), full_version))
}

pub fn header_map_to_table(
    lua: &Lua,
    headers: &HeaderMap,
    remove_content_headers: bool,
) -> LuaResult<LuaTable> {
    // Group the values of each header name directly from the map, borrowing
    // both name and value. The previous path cloned the whole HeaderMap at
    // the call site, then cloned every name and value twice into two
    // successive HashMaps before touching Lua.
    let mut entries: Vec<(&HeaderName, Vec<&str>)> = Vec::new();
    for (name, value) in headers {
        if remove_content_headers
            && (name.as_str() == CONTENT_ENCODING.as_str()
                || name.as_str() == CONTENT_LENGTH.as_str())
        {
            continue;
        }
        let Ok(value) = value.to_str() else {
            continue;
        };
        match entries.iter_mut().find(|entry| entry.0 == name) {
            Some(entry) => entry.1.push(value),
            None => entries.push((name, vec![value])),
        }
    }

    let table = lua.create_table_with_capacity(0, entries.len())?;
    for (name, values) in entries {
        let value = if values.len() == 1 {
            LuaValue::String(lua.create_string(values[0])?)
        } else {
            let array = lua.create_table_with_capacity(values.len(), 0)?;
            for value in values {
                array.raw_push(value)?;
            }
            array.set_readonly(true);
            LuaValue::Table(array)
        };
        table.raw_set(name.as_str(), value)?;
    }
    table.set_readonly(true);
    Ok(table)
}

pub fn hash_map_to_table(
    lua: &Lua,
    map: impl IntoIterator<Item = (String, Vec<String>)>,
    remove_content_headers: bool,
) -> LuaResult<LuaTable> {
    // Merge duplicate names as they arrive, reusing the owned name and
    // values - no second HashMap, no re-clone of every string.
    let mut entries: Vec<(String, Vec<String>)> = Vec::new();
    for (name, values) in map {
        if remove_content_headers
            && (name.as_str() == CONTENT_ENCODING.as_str()
                || name.as_str() == CONTENT_LENGTH.as_str())
        {
            continue;
        }
        match entries.iter_mut().find(|entry| entry.0 == name) {
            Some(entry) => entry.1.extend(values),
            None => entries.push((name, values)),
        }
    }

    let table = lua.create_table_with_capacity(0, entries.len())?;
    for (name, mut values) in entries {
        let value = if values.len() == 1 {
            LuaValue::String(lua.create_string(values.pop().expect("one value"))?)
        } else {
            let array = lua.create_table_with_capacity(values.len(), 0)?;
            for value in values {
                array.raw_push(value)?;
            }
            array.set_readonly(true);
            LuaValue::Table(array)
        };
        table.raw_set(name, value)?;
    }
    table.set_readonly(true);
    Ok(table)
}
