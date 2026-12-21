#![allow(clippy::cargo_common_metadata)]

use mlua::prelude::*;

mod invoke;
mod library;
mod signature;

pub use self::library::LuaLibrary;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/// Returns a string containing type definitions for the `ffi` library.
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/// Creates the `ffi` standard library module.
///
/// # Errors
///
/// Errors when out of memory.
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let t = lua.create_table()?;
    t.set("version", "sol-ffi")?;
    t.set(
        "load",
        lua.create_function(|_, path: String| LuaLibrary::load(&path))?,
    )?;
    Ok(t)
}
