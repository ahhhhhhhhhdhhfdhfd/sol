#![allow(clippy::cargo_common_metadata)]

use mlua::prelude::*;

use sol_utils::TableBuilder;

mod captures;
mod glob;
mod matches;
mod regex;

use self::regex::LuaRegex;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/**
    Returns a string containing type definitions for the `regex` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Creates the `regex` standard library module.

    # Errors

    Errors when out of memory.
*/
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let glob = TableBuilder::new(lua.clone())?
        .with_function("match", glob::match_glob)?
        .build_readonly()?;
    TableBuilder::new(lua)?
        .with_function("new", new_regex)?
        .with_function("escape", escape_regex)?
        .with_value("glob", glob)?
        .build_readonly()
}

fn new_regex(_: &Lua, (pattern, options): (String, Option<LuaTable>)) -> LuaResult<LuaRegex> {
    LuaRegex::with_options(pattern, options)
}

fn escape_regex(_: &Lua, text: LuaString) -> LuaResult<String> {
    let text = text.to_str()?;
    Ok(::regex::escape(&text))
}
