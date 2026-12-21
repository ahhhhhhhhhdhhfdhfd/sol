#![allow(clippy::cargo_common_metadata)]

use mlua::prelude::*;

mod global;
mod globals;
mod library;
mod require;

pub use self::global::SolStandardGlobal;
pub use self::globals::io::create as create_io_shim;
pub use self::globals::version::set_global_version;
pub use self::library::SolStandardLibrary;

/**
    Injects all standard globals into the given Lua state / VM.

    This **does not** include standard libraries - see `inject_std`.

    # Errors

    Errors when out of memory, or if *default* Lua globals are missing.
*/
pub fn inject_globals(lua: Lua) -> LuaResult<()> {
    for global in SolStandardGlobal::ALL {
        lua.globals()
            .set(global.name(), global.create(lua.clone())?)?;
    }
    Ok(())
}

/**
    Injects all standard libraries into the given Lua state / VM.

    # Errors

    Errors when out of memory, or if *default* Lua globals are missing.
*/
pub fn inject_std(lua: Lua) -> LuaResult<()> {
    for library in SolStandardLibrary::ALL {
        let alias = format!("@sol/{}", library.name());
        // Eager for libraries the runtime exposes as globals, lazy (built on
        // first access) for the rest - a script that never touches `net` or
        // `roblox` should not pay for constructing them.
        let module = if library.is_eager() {
            library.module(lua.clone())?
        } else {
            library.lazy_module(&lua)?
        };
        lua.register_module(&alias, module)?;
    }
    Ok(())
}
