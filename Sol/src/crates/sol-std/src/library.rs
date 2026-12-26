use std::{cell::Cell, str::FromStr};

use mlua::prelude::*;

/**
    A standard library provided by Sol.
*/
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
#[rustfmt::skip]
pub enum SolStandardLibrary {
    #[cfg(feature = "datetime")] DateTime,
    #[cfg(feature = "fs")]       Fs,
    #[cfg(feature = "luau")]     Luau,
    #[cfg(feature = "net")]      Net,
    #[cfg(feature = "task")]     Task,
    #[cfg(feature = "process")]  Process,
    #[cfg(feature = "regex")]    Regex,
    #[cfg(feature = "serde")]    Serde,
    #[cfg(feature = "stdio")]    Stdio,
    #[cfg(feature = "roblox")]   Roblox,
    #[cfg(feature = "ffi")]      Ffi,
    #[cfg(feature = "db")]       Db,
    #[cfg(feature = "thread")]   Thread,
    #[cfg(feature = "image")]    Image,
    #[cfg(feature = "archive")]  Archive,
}

impl SolStandardLibrary {
    /**
        All available standard libraries.
    */
    #[rustfmt::skip]
    pub const ALL: &'static [Self] = &[
        #[cfg(feature = "datetime")] Self::DateTime,
        #[cfg(feature = "fs")]       Self::Fs,
        #[cfg(feature = "luau")]     Self::Luau,
        #[cfg(feature = "net")]      Self::Net,
        #[cfg(feature = "task")]     Self::Task,
        #[cfg(feature = "process")]  Self::Process,
        #[cfg(feature = "regex")]    Self::Regex,
        #[cfg(feature = "serde")]    Self::Serde,
        #[cfg(feature = "stdio")]    Self::Stdio,
        #[cfg(feature = "roblox")]   Self::Roblox,
        #[cfg(feature = "ffi")]      Self::Ffi,
        #[cfg(feature = "db")]       Self::Db,
        #[cfg(feature = "thread")]   Self::Thread,
        #[cfg(feature = "image")]    Self::Image,
        #[cfg(feature = "archive")]  Self::Archive,
    ];

    /**
        Gets the name of the library, such as `datetime` or `fs`.
    */
    #[must_use]
    #[rustfmt::skip]
    #[allow(unreachable_patterns)]
    pub fn name(&self) -> &'static str {
        match self {
            #[cfg(feature = "datetime")] Self::DateTime => "datetime",
            #[cfg(feature = "fs")]       Self::Fs       => "fs",
            #[cfg(feature = "luau")]     Self::Luau     => "luau",
            #[cfg(feature = "net")]      Self::Net      => "net",
            #[cfg(feature = "task")]     Self::Task     => "task",
            #[cfg(feature = "process")]  Self::Process  => "process",
            #[cfg(feature = "regex")]    Self::Regex    => "regex",
            #[cfg(feature = "serde")]    Self::Serde    => "serde",
            #[cfg(feature = "stdio")]    Self::Stdio    => "stdio",
            #[cfg(feature = "roblox")]   Self::Roblox   => "roblox",
            #[cfg(feature = "ffi")]      Self::Ffi      => "ffi",
            #[cfg(feature = "db")]       Self::Db       => "db",
            #[cfg(feature = "thread")]   Self::Thread   => "thread",
            #[cfg(feature = "image")]    Self::Image    => "image",
            #[cfg(feature = "archive")]  Self::Archive  => "archive",

            _ => unreachable!("no standard library enabled"),
        }
    }

    /**
        Returns type definitions for the library.
    */
    #[must_use]
    #[rustfmt::skip]
    #[allow(unreachable_patterns)]
    pub fn typedefs(&self) -> String {
    	match self {
            #[cfg(feature = "datetime")] Self::DateTime => sol_std_datetime::typedefs(),
            #[cfg(feature = "fs")]       Self::Fs       => sol_std_fs::typedefs(),
            #[cfg(feature = "luau")]     Self::Luau     => sol_std_luau::typedefs(),
            #[cfg(feature = "net")]      Self::Net      => sol_std_net::typedefs(),
            #[cfg(feature = "task")]     Self::Task     => sol_std_task::typedefs(),
            #[cfg(feature = "process")]  Self::Process  => sol_std_process::typedefs(),
            #[cfg(feature = "regex")]    Self::Regex    => sol_std_regex::typedefs(),
            #[cfg(feature = "serde")]    Self::Serde    => sol_std_serde::typedefs(),
            #[cfg(feature = "stdio")]    Self::Stdio    => sol_std_stdio::typedefs(),
            #[cfg(feature = "roblox")]   Self::Roblox   => sol_std_roblox::typedefs(),
            #[cfg(feature = "ffi")]      Self::Ffi      => sol_std_ffi::typedefs(),
            #[cfg(feature = "db")]       Self::Db       => sol_std_db::typedefs(),
            #[cfg(feature = "thread")]   Self::Thread   => sol_std_thread::typedefs(),
            #[cfg(feature = "image")]    Self::Image    => sol_std_image::typedefs(),
            #[cfg(feature = "archive")]  Self::Archive  => sol_std_archive::typedefs(),

            _ => unreachable!("no standard library enabled"),
        }
    }

    /**
        Creates the Lua module for the library.

        # Errors

        If the library could not be created.
    */
    #[rustfmt::skip]
    #[allow(unreachable_patterns)]
    pub fn module(&self, lua: Lua) -> LuaResult<LuaTable> {
        let mod_lua = lua.clone();
        let res: LuaResult<LuaTable> = match self {
            #[cfg(feature = "datetime")] Self::DateTime => sol_std_datetime::module(mod_lua),
            #[cfg(feature = "fs")]       Self::Fs       => sol_std_fs::module(mod_lua),
            #[cfg(feature = "luau")]     Self::Luau     => sol_std_luau::module(mod_lua),
            #[cfg(feature = "net")]      Self::Net      => sol_std_net::module(mod_lua),
            #[cfg(feature = "task")]     Self::Task     => sol_std_task::module(mod_lua),
            #[cfg(feature = "process")]  Self::Process  => sol_std_process::module(mod_lua),
            #[cfg(feature = "regex")]    Self::Regex    => sol_std_regex::module(mod_lua),
            #[cfg(feature = "serde")]    Self::Serde    => sol_std_serde::module(mod_lua),
            #[cfg(feature = "stdio")]    Self::Stdio    => sol_std_stdio::module(mod_lua),
            #[cfg(feature = "roblox")]   Self::Roblox   => sol_std_roblox::module(mod_lua),
            #[cfg(feature = "ffi")]      Self::Ffi      => sol_std_ffi::module(mod_lua),
            #[cfg(feature = "db")]       Self::Db       => sol_std_db::module(mod_lua),
            #[cfg(feature = "thread")]   Self::Thread   => sol_std_thread::module(mod_lua),
            #[cfg(feature = "image")]    Self::Image    => sol_std_image::module(mod_lua),
            #[cfg(feature = "archive")]  Self::Archive  => sol_std_archive::module(mod_lua),

            _ => unreachable!("no standard library enabled"),
        };
        match res {
            Ok(v) => Ok(v),
            Err(e) => Err(e.context(format!(
                "Failed to create standard library '{}'",
                self.name()
            ))),
        }
    }

    /**
        Whether the runtime must create this library before the guest script
        starts, because a global is injected from it:

        - `fs` backs the `fs` and `io` globals,
        - `task` backs the `task` global,
        - `roblox` injects the `Enum` global and the Roblox datatype
          constructors (`Instance`, `Vector3`, `CFrame`, ...), plus
          `game`, `workspace` and `DateTime`.

        Every other library is only reachable through `require`, so it can
        wait until the guest actually asks for it.
    */
    #[must_use]
    pub fn is_eager(&self) -> bool {
        Self::EAGER.contains(self)
    }

    #[rustfmt::skip]
    const EAGER: &'static [Self] = &[
        #[cfg(feature = "fs")]     Self::Fs,
        #[cfg(feature = "task")]   Self::Task,
        #[cfg(feature = "roblox")] Self::Roblox,
    ];

    /**
        Creates a table that stands in for this library and builds it on
        first access.

        The proxy is what gets registered under `@sol/<name>`, so module
        identity and the `require` cache behave exactly as before; after the
        first indexed access the proxy holds every entry of the real module,
        its metatable and its readonly flag.

        # Errors

        If the proxy can not be created.
    */
    pub fn lazy_module(&self, lua: &Lua) -> LuaResult<LuaTable> {
        let library = *self;
        let proxy = lua.create_table()?;
        let meta = lua.create_table()?;
        let building = Cell::new(false);

        meta.set(
            "__index",
            lua.create_function(move |lua, (this, key): (LuaTable, LuaValue)| {
                if building.replace(true) {
                    return Err(LuaError::runtime(format!(
                        "recursive access while creating standard library '{}'",
                        library.name()
                    )));
                }
                let result = library.fill_proxy(lua, &this);
                building.set(false);
                result?;
                this.get::<LuaValue>(key)
            })?,
        )?;

        proxy.set_metatable(Some(meta))?;
        // The real module is a readonly table (a VM flag, not a metatable).
        // Mirror that from the start so writes - including rawset - fail with
        // the VM's own error before the module is built, not just after.
        proxy.set_readonly(true);
        Ok(proxy)
    }

    fn fill_proxy(&self, lua: &Lua, proxy: &LuaTable) -> LuaResult<()> {
        let module = self.module((*lua).clone())?;
        // The copy below writes through the readonly flag this proxy shares
        // with the real module, so lift it for the duration (single-threaded,
        // no guest code runs in between) and copy the module's final state
        // back afterwards.
        proxy.set_readonly(false);
        for pair in module.pairs::<LuaValue, LuaValue>() {
            let (key, value) = pair?;
            proxy.raw_set(key, value)?;
        }
        proxy.set_metatable(module.metatable())?;
        proxy.set_readonly(module.is_readonly());
        Ok(())
    }
}

impl FromStr for SolStandardLibrary {
    type Err = String;
    #[rustfmt::skip]
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let low = s.trim().to_ascii_lowercase();
        Ok(match low.as_str() {
            #[cfg(feature = "datetime")] "datetime" => Self::DateTime,
            #[cfg(feature = "fs")]       "fs"       => Self::Fs,
            #[cfg(feature = "luau")]     "luau"     => Self::Luau,
            #[cfg(feature = "net")]      "net"      => Self::Net,
            #[cfg(feature = "task")]     "task"     => Self::Task,
            #[cfg(feature = "process")]  "process"  => Self::Process,
            #[cfg(feature = "regex")]    "regex"    => Self::Regex,
            #[cfg(feature = "serde")]    "serde"    => Self::Serde,
            #[cfg(feature = "stdio")]    "stdio"    => Self::Stdio,
            #[cfg(feature = "roblox")]   "roblox"   => Self::Roblox,
            #[cfg(feature = "ffi")]      "ffi"      => Self::Ffi,
            #[cfg(feature = "db")]       "db"       => Self::Db,
            #[cfg(feature = "thread")]   "thread"   => Self::Thread,
            #[cfg(feature = "image")]    "image"    => Self::Image,
            #[cfg(feature = "archive")]  "archive"  => Self::Archive,

            _ => {
                return Err(format!(
                    "Unknown standard library '{low}'\nValid libraries are: {}",
                    Self::ALL
                        .iter()
                        .map(Self::name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
        })
    }
}
