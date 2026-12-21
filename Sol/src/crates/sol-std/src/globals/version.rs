use mlua::prelude::*;

use sol_utils::get_version_string;

struct Version(String);

impl LuaUserData for Version {}

pub fn create(lua: Lua) -> LuaResult<LuaValue> {
    // `_VERSION` stays the genuine Luau VM version string ("Luau 0.x"),
    // exactly as Roblox and the standalone Luau CLI expose it. The Sol
    // build identity is published separately as the `solVersion` global
    // so nothing shadows the real name scripts inspect.
    let vm_version: LuaValue = lua.globals().get("_VERSION")?;
    let v = match lua.app_data_ref::<Version>() {
        Some(v) => v.0.clone(),
        None => env!("CARGO_PKG_VERSION").to_string(),
    };
    let sol_version = get_version_string(&lua, v);
    lua.globals().set("solVersion", sol_version)?;
    Ok(vm_version)
}

/**
    Overrides the version string to be used by the `_VERSION` global.

    The global will be a string in the format `Sol x.y.z+luau`,
    where `x.y.z` is the string passed to this function.

    The version string passed should be the version of the Sol runtime,
    obtained from `env!("CARGO_PKG_VERSION")` or a similar mechanism.

    # Panics

    Panics if the version string is empty or contains invalid characters.
*/
pub fn set_global_version(lua: &Lua, version: impl Into<String>) {
    let v = version.into();
    let _ = get_version_string(lua, &v); // Validate version string
    lua.set_app_data(Version(v));
}
