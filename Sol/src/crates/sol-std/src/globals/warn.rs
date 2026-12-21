use std::io::Write;

use mlua::prelude::*;

use super::print::write_args;

pub fn create(lua: Lua) -> LuaResult<LuaValue> {
    // Capture the original `tostring` function so that a guest replacing
    // the global cannot change how `warn` formats values.
    let tostring: LuaFunction = lua.globals().get("tostring")?;
    let f = lua.create_function(move |_: &Lua, args: LuaMultiValue| {
        // Genuine `warn` outputs tab-joined `tostring` values with no
        // label or styling applied to the text itself.
        let stdout = std::io::stdout();
        let mut stdout = stdout.lock();
        write_args(&tostring, args, &mut stdout)?;
        stdout.flush()?;
        Ok(())
    })?;
    f.into_lua(&lua)
}
