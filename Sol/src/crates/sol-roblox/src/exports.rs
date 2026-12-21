use mlua::prelude::*;

/**
    Trait for any item that should be exported as part of the `roblox` built-in library.

    This may be an enum or a struct that should export constants and/or constructs.

    ### Example usage

    ```rs
    use mlua::prelude::*;

    struct MyType(usize);

    impl MyType {
        pub fn new(n: usize) -> Self {
            Self(n)
        }
    }

    impl LuaExportsTable for MyType {
        const EXPORT_NAME: &'static str = "MyType";

        fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
            let my_type_new = |lua, n: Option<usize>| {
                Self::new(n.unwrap_or_default())
            };

            TableBuilder::new(lua)?
                .with_function("new", my_type_new)?
                .build_readonly()
        }
    }

    impl LuaUserData for MyType {
        // ...
    }
    ```
*/
pub trait LuaExportsTable {
    const EXPORT_NAME: &'static str;

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable>;
}

/**
    Exports a single item that implements the [`LuaExportsTable`] trait.

    Returns the name of the export, as well as the export table.

    ### Example usage

    ```rs
    let lua: mlua::Lua::new();

    let (name1, table1) = export::<Type1>(lua)?;
    let (name2, table2) = export::<Type2>(lua)?;
    ```
*/
/**
    Executor-shaped names that must never be published into a guest env.

    A plain Sol/Roblox-like guest must not see executor APIs
    (getgenv, hookfunction, Drawing, ...). This denylist is enforced at
    `export` below — the single choke point for every datatype/class
    table — so a future export carrying one of these names fails closed
    with an error instead of silently leaking into the guest env.
    Keep in sync with the mirror list in `sol-std-roblox` (`src/lib.rs`).
*/
const EXECUTOR_EXPORT_NAMES: &[&str] = &[
    "getgenv",
    "gethui",
    "cloneref",
    "compareinstances",
    "hookfunction",
    "newcclosure",
    "clonefunction",
    "newlclosure",
    "getconnections",
    "hookmetamethod",
    "getnamecallmethod",
    "getrawmetatable",
    "getgc",
    "getreg",
    "crypt",
    "cache",
    "Drawing",
    "setfpscap",
    "queue_on_teleport",
    "identifyexecutor",
    "getinstances",
    "getsenv",
    "fireclickdetector",
    "fireproximityprompt",
    "setidentity",
    "getidentity",
    "checkcaller",
    "iscclosure",
    "islclosure",
    "decompile",
    "setclipboard",
    "syn",
];

fn is_executor_name(name: &str) -> bool {
    EXECUTOR_EXPORT_NAMES.iter().any(|n| *n == name)
}

pub fn export<T>(lua: Lua) -> LuaResult<(&'static str, LuaValue)>
where
    T: LuaExportsTable,
{
    let name = T::EXPORT_NAME;
    if is_executor_name(name) {
        return Err(LuaError::runtime(format!(
            "Refusing to export executor-shaped name '{name}' into the guest env"
        )));
    }
    let table: LuaTable = <T as LuaExportsTable>::create_exports_table(lua.clone())?;
    for pair in table.pairs::<LuaValue, LuaValue>() {
        let (key, _) = pair?;
        if let LuaValue::String(key) = key {
            let key = key.to_str()?;
            if is_executor_name(&key) {
                return Err(LuaError::runtime(format!(
                    "Export '{name}' carries executor-shaped key '{key}'; refusing to publish it into the guest env"
                )));
            }
        }
    }
    Ok((name, table.into_lua(&lua)?))
}
