#![allow(clippy::cargo_common_metadata)]

use mlua::prelude::*;

mod lua_image;

use lua_image::LuaImage;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/// Returns a string containing type definitions for the `image` library.
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/// Creates the `image` standard library module.
///
/// # Errors
///
/// Errors when out of memory.
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let t = lua.create_table()?;
    t.set("version", "sol-image")?;
    t.set("new", lua.create_function(new_image)?)?;
    t.set("decode", lua.create_function(decode)?)?;
    t.set("encode", lua.create_function(encode)?)?;
    t.set_readonly(true);
    Ok(t)
}

fn new_image(_: &Lua, (width, height, fill): (u32, u32, Option<LuaTable>)) -> LuaResult<LuaImage> {
    LuaImage::new(width, height, fill.as_ref())
}

fn decode(_: &Lua, bytes: LuaValue) -> LuaResult<LuaImage> {
    let bytes = lua_image::bytes_argument(bytes, "decode", 1)?;
    LuaImage::decode(&bytes)
}

fn encode(
    lua: &Lua,
    (img, format, options): (LuaAnyUserData, String, Option<LuaTable>),
) -> LuaResult<LuaBuffer> {
    let img = lua_image::borrow_image(&img, "encode", 1)?;
    let quality = lua_image::parse_quality(options.as_ref(), "encode", 3)?;
    let bytes = img.encode_named(&format, quality, "encode", 2)?;
    lua.create_buffer(bytes)
}
