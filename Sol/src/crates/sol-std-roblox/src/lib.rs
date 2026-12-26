#![allow(clippy::cargo_common_metadata)]

use std::sync::OnceLock;

use mlua::prelude::*;
use mlua_luau_scheduler::LuaSpawnExt;

use sol_roblox::{
    document::{Document, DocumentError, DocumentFormat, DocumentKind},
    instance::{
        Instance, instance_to_lua, instances_to_lua, register_custom_class,
        registry::InstanceRegistry,
    },
    reflection::Database as ReflectionDatabase,
};

static REFLECTION_DATABASE: OnceLock<ReflectionDatabase> = OnceLock::new();

use sol_utils::TableBuilder;
use roblox_install::RobloxStudio;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/**
    Returns a string containing type definitions for the `roblox` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Executor-shaped names that must never reach the guest-visible
    `roblox` module table. `sol_roblox::module` publishes its
    datatypes/classes through `export()` (which enforces its own copy
    of this denylist in `crates/sol-roblox/src/exports.rs`), but
    singletons such as `Enum` bypass that path — so the constants are
    re-checked here, fail-closed, before they are republished.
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

/// Registry key holding the per-state `game`/`workspace` singletons.
const ROBLOX_GLOBALS_REGISTRY_KEY: &str = "__sol_roblox_globals";

/**
    Datatype constructors that a genuine Roblox client exposes as
    globals, by their `@sol/roblox` export name.

    Only names that really are engine globals are listed: `UniqueId`,
    `FloatCurveKey`, `RotationCurveKey` and `Path2DControlPoint` are
    exported datatypes but are not constructible globals in Roblox, so
    they stay reachable only through `require("@sol/roblox")`.
*/
const DATATYPE_GLOBALS: &[&str] = &[
    "Axes",
    "BrickColor",
    "CFrame",
    "Color3",
    "ColorSequence",
    "ColorSequenceKeypoint",
    "Content",
    "Faces",
    "Font",
    "Instance",
    "NumberRange",
    "NumberSequence",
    "NumberSequenceKeypoint",
    "PathWaypoint",
    "PhysicalProperties",
    "Random",
    "Ray",
    "Rect",
    "Region3",
    "Region3int16",
    "TweenInfo",
    "UDim",
    "UDim2",
    "Vector2",
    "Vector2int16",
    "Vector3",
    "Vector3int16",
];

/**
    Creates (once per Lua state) and returns the `game` and `workspace`
    singletons.

    `game` is a regular `DataModel` instance in the sol-roblox instance
    registry and `workspace` is its `Workspace` child, so the property
    getter (`game.Workspace`), `GetService`/`FindService`, and the
    `workspace` global all resolve to the same interned userdata.

    # Errors

    Errors when out of memory, or if the instances can not be created
    or converted to Lua values.
*/
fn roblox_singletons(lua: &Lua) -> LuaResult<(LuaValue, LuaValue)> {
    if let Ok(cached) = lua.named_registry_value::<LuaTable>(ROBLOX_GLOBALS_REGISTRY_KEY) {
        let game: LuaValue = cached.get("game")?;
        let workspace: LuaValue = cached.get("workspace")?;
        return Ok((game, workspace));
    }

    let game = Instance::new_orphaned("DataModel");
    let workspace = match game.find_child(|child| child.class.as_str() == "Workspace") {
        Some(workspace) => workspace,
        None => {
            let workspace = Instance::new_in_dom(game.dom_id, "Workspace");
            workspace.set_parent(Some(game));
            workspace
        }
    };

    let game = instance_to_lua(lua, game)?;
    let workspace = instance_to_lua(lua, workspace)?;

    let cached = lua.create_table()?;
    cached.set("game", game.clone())?;
    cached.set("workspace", workspace.clone())?;
    lua.set_named_registry_value(ROBLOX_GLOBALS_REGISTRY_KEY, &cached)?;

    Ok((game, workspace))
}

/**
    Injects the Roblox globals into the given Lua state / VM.

    Every name is the exact same value the `roblox` library returns, so
    `rawequal(Enum, require("@sol/roblox").Enum)` holds and items reached
    through either path are identical:

    - `Enum` and the datatype constructors listed in [`DATATYPE_GLOBALS`]
      (`Instance`, `Vector3`, `CFrame`, `Color3`, `UDim2`, ...),
    - `game` and `workspace`, see [`roblox_singletons`],
    - `shared`, a plain table shared by every script in the VM,
    - `DateTime`, from the `datetime` standard library.

    # Errors

    Errors when out of memory, if the given module is missing one of the
    globals, or if the `game`/`workspace` singletons can not be created.
*/
pub fn inject_globals(lua: &Lua, roblox_module: &LuaTable) -> LuaResult<()> {
    let globals = lua.globals();

    let enum_value: LuaValue = roblox_module.get("Enum")?;
    if enum_value.is_nil() {
        return Err(LuaError::runtime(
            "roblox module does not export the Enum singleton",
        ));
    }
    globals.set("Enum", enum_value)?;

    for name in DATATYPE_GLOBALS {
        let value: LuaValue = roblox_module.get(*name)?;
        if value.is_nil() {
            return Err(LuaError::runtime(format!(
                "roblox module does not export the {name} datatype",
            )));
        }
        globals.set(*name, value)?;
    }

    let (game, workspace) = roblox_singletons(lua)?;
    globals.set("game", game)?;
    globals.set("workspace", workspace)?;

    // `shared` is the plain per-VM table every script in a place sees; Sol
    // runs each place in one Lua state, so a fresh table per state is exact.
    let shared = lua.create_table()?;
    globals.set("shared", shared)?;

    globals.set("DateTime", sol_std_datetime::module(lua.clone())?)?;

    Ok(())
}

/**
    Creates the `roblox` standard library module.

    Also injects the Roblox globals - `Enum`, the datatype constructors,
    `game`, `workspace` and `DateTime` - see [`inject_globals`].

    # Errors

    Errors when out of memory, if an executor-shaped name would be
    republished into the guest-visible module table, or if the globals
    can not be injected.
*/
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let mut roblox_constants = Vec::new();

    let roblox_module = sol_roblox::module(lua.clone())?;
    // The `Enum` global is an `Enums` object; publish the same userdata under
    // both names so `roblox.Enums:GetEnums()` matches `Enum:GetEnums()`.
    let enums_singleton: LuaValue = roblox_module.get("Enum")?;
    for pair in roblox_module.pairs::<LuaValue, LuaValue>() {
        let (key, value) = pair?;
        if let LuaValue::String(name) = &key {
            let name = name.to_str()?;
            if is_executor_name(&name) {
                return Err(LuaError::runtime(format!(
                    "Refusing to republish executor-shaped name '{name}' from the roblox module into the guest env"
                )));
            }
        }
        roblox_constants.push((key, value));
    }
    if !enums_singleton.is_nil() {
        roblox_constants.push((
            LuaValue::String(lua.create_string("Enums")?),
            enums_singleton,
        ));
    }

    let module = TableBuilder::new(lua.clone())?
        .with_values(roblox_constants)?
        .with_async_function("deserializePlace", deserialize_place)?
        .with_async_function("deserializeModel", deserialize_model)?
        .with_async_function("serializePlace", serialize_place)?
        .with_async_function("serializeModel", serialize_model)?
        .with_function("getAuthCookie", get_auth_cookie)?
        .with_function("getReflectionDatabase", get_reflection_database)?
        .with_function("implementProperty", implement_property)?
        .with_function("implementMethod", implement_method)?
        .with_function("registerClass", register_class)?
        .with_function("registerService", register_service)?
        .with_function("studioApplicationPath", studio_application_path)?
        .with_function("studioContentPath", studio_content_path)?
        .with_function("studioPluginPath", studio_plugin_path)?
        .with_function("studioBuiltinPluginPath", studio_builtin_plugin_path)?
        .build_readonly()?;
    inject_globals(&lua, &module)?;
    Ok(module)
}

async fn deserialize_place(lua: Lua, contents: LuaString) -> LuaResult<LuaValue> {
    let bytes = contents.as_bytes().to_vec();
    let fut = lua.spawn_blocking(move || {
        let doc = Document::from_bytes(bytes, DocumentKind::Place)?;
        let data_model = doc.into_data_model_instance()?;
        Ok::<_, DocumentError>(data_model)
    });
    let data_model = fut.await.into_lua_err()?;
    instance_to_lua(&lua, data_model)
}

async fn deserialize_model(lua: Lua, contents: LuaString) -> LuaResult<LuaValue> {
    let bytes = contents.as_bytes().to_vec();
    let fut = lua.spawn_blocking(move || {
        let doc = Document::from_bytes(bytes, DocumentKind::Model)?;
        let instance_array = doc.into_instance_array()?;
        Ok::<_, DocumentError>(instance_array)
    });
    let instance_array = fut.await.into_lua_err()?;
    instances_to_lua(&lua, instance_array)
}

async fn serialize_place(
    lua: Lua,
    (data_model, as_xml): (LuaUserDataRef<Instance>, Option<bool>),
) -> LuaResult<LuaString> {
    let data_model = *data_model;
    let fut = lua.spawn_blocking(move || {
        let doc = Document::from_data_model_instance(data_model)?;
        let bytes = doc.to_bytes_with_format(match as_xml {
            Some(true) => DocumentFormat::Xml,
            _ => DocumentFormat::Binary,
        })?;
        Ok::<_, DocumentError>(bytes)
    });
    let bytes = fut.await.into_lua_err()?;
    lua.create_string(bytes)
}

async fn serialize_model(
    lua: Lua,
    (instances, as_xml): (Vec<LuaUserDataRef<Instance>>, Option<bool>),
) -> LuaResult<LuaString> {
    let instances = instances.iter().map(|i| **i).collect();
    let fut = lua.spawn_blocking(move || {
        let doc = Document::from_instance_array(instances)?;
        let bytes = doc.to_bytes_with_format(match as_xml {
            Some(true) => DocumentFormat::Xml,
            _ => DocumentFormat::Binary,
        })?;
        Ok::<_, DocumentError>(bytes)
    });
    let bytes = fut.await.into_lua_err()?;
    lua.create_string(bytes)
}

fn get_auth_cookie(_: &Lua, raw: Option<bool>) -> LuaResult<Option<String>> {
    if matches!(raw, Some(true)) {
        Ok(rbx_cookie::get_value())
    } else {
        Ok(rbx_cookie::get())
    }
}

fn get_reflection_database(_: &Lua, _: ()) -> LuaResult<ReflectionDatabase> {
    Ok(*REFLECTION_DATABASE.get_or_init(ReflectionDatabase::new))
}

fn implement_property(
    lua: &Lua,
    (class_name, property_name, property_getter, property_setter): (
        String,
        String,
        LuaFunction,
        Option<LuaFunction>,
    ),
) -> LuaResult<()> {
    let property_setter = if let Some(setter) = property_setter {
        setter
    } else {
        let property_name = property_name.clone();
        lua.create_function(move |_, _: LuaMultiValue| {
            Err::<(), _>(LuaError::runtime(format!(
                "Property '{property_name}' is read-only"
            )))
        })?
    };
    InstanceRegistry::insert_property_getter(lua, &class_name, &property_name, property_getter)
        .into_lua_err()?;
    InstanceRegistry::insert_property_setter(lua, &class_name, &property_name, property_setter)
        .into_lua_err()?;
    Ok(())
}

fn implement_method(
    lua: &Lua,
    (class_name, method_name, method): (String, String, LuaFunction),
) -> LuaResult<()> {
    InstanceRegistry::insert_method(lua, &class_name, &method_name, method).into_lua_err()?;
    Ok(())
}

fn register_class(
    _: &Lua,
    (class_name, super_class_name): (String, Option<String>),
) -> LuaResult<()> {
    let super_class_name = super_class_name.unwrap_or_else(|| "Instance".to_string());
    register_custom_class(&class_name, &super_class_name, false).into_lua_err()
}

fn register_service(_: &Lua, service_name: String) -> LuaResult<()> {
    register_custom_class(&service_name, "Instance", true).into_lua_err()
}

fn studio_application_path(_: &Lua, _: ()) -> LuaResult<String> {
    RobloxStudio::locate()
        .map(|rs| rs.application_path().display().to_string())
        .map_err(LuaError::external)
}

fn studio_content_path(_: &Lua, _: ()) -> LuaResult<String> {
    RobloxStudio::locate()
        .map(|rs| rs.content_path().display().to_string())
        .map_err(LuaError::external)
}

fn studio_plugin_path(_: &Lua, _: ()) -> LuaResult<String> {
    RobloxStudio::locate()
        .map(|rs| rs.plugins_path().display().to_string())
        .map_err(LuaError::external)
}

fn studio_builtin_plugin_path(_: &Lua, _: ()) -> LuaResult<String> {
    RobloxStudio::locate()
        .map(|rs| rs.built_in_plugins_path().display().to_string())
        .map_err(LuaError::external)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_and_enums_share_one_singleton_and_the_global() {
        let lua = Lua::new();
        let module = module(lua.clone()).unwrap();
        lua.globals().set("roblox", module).unwrap();
        lua.load(
            r#"
                assert(rawequal(Enum, roblox.Enum))
                assert(rawequal(Enum, roblox.Enums))
                assert(tostring(Enum) == "Enum")
                assert(#roblox.Enums:GetEnums() > 600)
            "#,
        )
        .exec()
        .unwrap();
    }

    #[test]
    fn datatypes_and_singletons_are_globals() {
        let lua = Lua::new();
        let module = module(lua.clone()).unwrap();
        lua.globals().set("roblox", module).unwrap();
        lua.load(
            r#"
                for _, name in {
                    "Instance", "Vector3", "Vector2", "CFrame", "Color3",
                    "UDim", "UDim2", "BrickColor", "Ray", "Region3", "Rect",
                    "NumberRange", "NumberSequence", "ColorSequence",
                    "PhysicalProperties", "TweenInfo", "Font", "Axes", "Faces",
                    "Random",
                } do
                    assert(typeof(_G[name]) == "table", name .. " is not a global")
                    assert(rawequal(_G[name], roblox[name]), name .. " differs")
                end
                assert(typeof(shared) == "table")
                assert(rawequal(shared, _G.shared))
                assert(typeof(game) == "Instance")
                assert(typeof(workspace) == "Instance")
                assert(game.Workspace == workspace)
                assert(workspace.Parent == game)
                assert(typeof(DateTime) == "table")
                assert(typeof(DateTime.now()) == "DateTime")
            "#,
        )
        .exec()
        .unwrap();
    }
}
