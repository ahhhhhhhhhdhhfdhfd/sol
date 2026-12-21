use mlua::prelude::*;

pub fn create(lua: Lua) -> LuaResult<LuaValue> {
    let globals = lua.globals();

    // After sandboxing, `lua.globals()` is the writable environment proxy
    // whose metatable `__index` points at the original (frozen) globals
    // table. Genuine Luau exposes that frozen table as `_G`, so return it
    // directly instead of a fresh, empty clone.
    if let Some(metatable) = globals.metatable()
        && let Ok(index) = metatable.get::<LuaTable>("__index")
    {
        return Ok(LuaValue::Table(index));
    }

    Ok(LuaValue::Table(globals))
}
