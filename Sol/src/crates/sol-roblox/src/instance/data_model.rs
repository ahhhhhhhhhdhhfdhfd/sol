use mlua::prelude::*;

use rbx_dom_weak::types::Variant as DomValue;

use crate::{
    datatypes::{
        conversion::DomValueToLua,
        types::{
            Color3 as LuaColor3, EnumItem, TweenInfo, Vector3 as LuaVector3, enum_item_to_lua,
        },
    },
    shared::{
        classes::{
            add_class_restricted_getter, add_class_restricted_method, add_class_restricted_setter,
            get_or_create_property_ref_instance,
        },
        instance::{class_exists, class_is_a_service, find_property_info},
    },
};

use super::{
    Instance, base, base::format_luau_number, humanoid, instance_error_display, instance_to_lua,
    instances_to_lua, opt_instance_to_lua, registry::InstanceRegistry, signals,
};

pub const CLASS_NAME: &str = "DataModel";

pub fn add_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    add_class_restricted_getter(f, CLASS_NAME, "Workspace", data_model_get_workspace);
    add_class_restricted_setter(f, CLASS_NAME, "Workspace", data_model_set_workspace);
    add_class_restricted_getter(f, CLASS_NAME, "RunService", data_model_get_run_service);
    add_class_restricted_setter(f, CLASS_NAME, "RunService", data_model_set_run_service);
    add_run_service_fields(f);
    add_tween_fields(f);
    add_pathfinding_fields(f);
    add_players_fields(f);
    add_lighting_fields(f);
    add_pages_fields(f);
    add_teleport_fields(f);
    add_service_default_fields(f);
}

pub fn add_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(m, CLASS_NAME, "GetService", data_model_get_service);
    add_class_restricted_method(m, CLASS_NAME, "FindService", data_model_find_service);
    add_run_service_methods(m);
    add_tween_service_methods(m);
    add_physics_service_methods(m);
    add_pathfinding_methods(m);
    add_path_methods(m);
    add_http_service_methods(m);
    add_players_methods(m);
    add_lighting_methods(m);
    add_data_store_service_methods(m);
    add_global_data_store_methods(m);
    add_ordered_data_store_methods(m);
    add_pages_methods(m);
    add_memory_store_service_methods(m);
    add_memory_store_hash_map_methods(m);
    add_memory_store_queue_methods(m);
    add_memory_store_sorted_map_methods(m);
    add_messaging_service_methods(m);
    add_teleport_service_methods(m);
    add_shared_store_methods(m);
}

/**
    Get the workspace parented under this datamodel, or create it if it doesn't exist.

    ### See Also
    * [`Terrain`](https://create.roblox.com/docs/reference/engine/classes/Workspace#Terrain)
      on the Roblox Developer Hub
*/
fn data_model_get_workspace(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    get_or_create_property_ref_instance(lua, this, "Workspace", "Workspace")
}

/**
    The Workspace property only exposes the Workspace singleton; the engine
    rejects assignment to it.
*/
fn data_model_set_workspace(_lua: &Lua, _this: &Instance, _value: LuaValue) -> LuaResult<()> {
    Err(LuaError::RuntimeError(
        "Unable to assign property Workspace. Property is read only".to_string(),
    ))
}

/**
    The `RunService` singleton parented under this datamodel, created on first access.

    ### See Also
    * [`RunService`](https://create.roblox.com/docs/reference/engine/classes/DataModel#RunService)
      on the Roblox Developer Hub
*/
fn data_model_get_run_service(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    get_or_create_property_ref_instance(lua, this, "RunService", "RunService")
}

fn data_model_set_run_service(_lua: &Lua, _this: &Instance, _value: LuaValue) -> LuaResult<()> {
    Err(LuaError::RuntimeError(
        "Unable to assign property RunService. Property is read only".to_string(),
    ))
}

/**
    Reads the service-name argument the way the engine's C boundary does.

    A nil argument is reported as missing; strings are cut at the first NUL
    byte; tables show as `{}` and every other value through its text form.
*/
fn service_name_arg(lua: &Lua, values: &[LuaValue]) -> LuaResult<String> {
    match values.first() {
        None | Some(LuaValue::Nil) => Err(LuaError::RuntimeError(
            "Argument 1 missing or nil".to_string(),
        )),
        Some(LuaValue::String(name)) => {
            let name = name.to_string_lossy();
            Ok(name.split('\0').next().unwrap_or("").to_string())
        }
        Some(LuaValue::Table(_)) => Ok("{}".to_string()),
        Some(LuaValue::Integer(value)) => Ok(value.to_string()),
        Some(LuaValue::Number(value)) => Ok(format_luau_number(*value)),
        Some(LuaValue::Boolean(value)) => Ok(value.to_string()),
        Some(other) => Ok(lua
            .coerce_string(other.clone())?
            .map(|text| text.to_string_lossy())
            .unwrap_or_default()),
    }
}

/**
    Whether a class is a service the DataModel exposes.

    Services are `Service`-tagged in the reflection database, except for
    `UserSettings`, which the engine nonetheless parents to the DataModel and
    resolves through `GetService` (it is the settings aggregator, not a
    regular instance).
*/
fn is_service_class(class_name: &str) -> bool {
    class_name == "UserSettings" || matches!(class_is_a_service(class_name), Some(true))
}

/**
    Gets or creates a service for this `DataModel`.

    ### See Also
    * [`GetService`](https://create.roblox.com/docs/reference/engine/classes/ServiceProvider#GetService)
      on the Roblox Developer Hub
*/
fn data_model_get_service(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let service_name = service_name_arg(lua, &values)?;
    if !is_service_class(&service_name) {
        return Err(LuaError::RuntimeError(format!(
            "'{service_name}' is not a valid Service name",
        )));
    }
    if let Some(service) = this.find_child(|child| child.class == service_name) {
        instance_to_lua(lua, service)
    } else {
        // Create the service inside this DataModel's dom so parenting it
        // below stays within the dom (no cross-dom transfer).
        let service = Instance::new_in_dom(this.dom_id, &service_name);
        service.set_parent(Some(*this));
        instance_to_lua(lua, service)
    }
}

/**
    Gets a service for this `DataModel`, if it exists.

    ### See Also
    * [`FindService`](https://create.roblox.com/docs/reference/engine/classes/ServiceProvider#FindService)
      on the Roblox Developer Hub
*/
fn data_model_find_service(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let service_name = service_name_arg(lua, &values)?;
    if !is_service_class(&service_name) {
        // A class that exists but is not a service has no service to find:
        // the engine answers nil (`game:FindService("Part")` is nil). Only a
        // name that is not a class at all is an error.
        if class_exists(&service_name) {
            return Ok(LuaValue::Nil);
        }
        return Err(LuaError::RuntimeError(format!(
            "'{service_name}' is not a valid Service name",
        )));
    }
    opt_instance_to_lua(lua, this.find_child(|child| child.class == service_name))
}

/* ================================================================== */
/* Shared service state                                               */
/* ================================================================== */

/*
    Service state that cannot live in the instance tree (Lua values,
    callbacks, in-memory stores) is kept in one Lua registry table keyed by
    strings. This mirrors how the signal registry already works: the state
    outlives individual userdata and is shared by every instance referring
    to the same service or document.
*/
const SERVICES_STATE_KEY: &str = "__sol_services_state";
const MAX_DATA_STORE_NAME_LENGTH: usize = 50;
const MAX_DATA_STORE_KEY_LENGTH: usize = 50;
const MAX_COLLISION_GROUP_NAME_LENGTH: usize = 32;
const MAX_COLLISION_GROUPS: u32 = 32;

fn services_state(lua: &Lua) -> LuaResult<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(SERVICES_STATE_KEY) {
        return Ok(table);
    }
    let table = lua.create_table()?;
    lua.set_named_registry_value(SERVICES_STATE_KEY, &table)?;
    Ok(table)
}

fn state_slot(lua: &Lua, key: &str) -> LuaResult<LuaTable> {
    let state = services_state(lua)?;
    match state.get::<LuaValue>(key) {
        Ok(LuaValue::Table(slot)) => Ok(slot),
        _ => {
            let slot = lua.create_table()?;
            state.set(key, &slot)?;
            Ok(slot)
        }
    }
}

fn stored_table(lua: &Lua, slot: &LuaTable, field: &str) -> LuaResult<LuaTable> {
    match slot.get::<LuaValue>(field) {
        Ok(LuaValue::Table(table)) => Ok(table),
        _ => {
            let table = lua.create_table()?;
            slot.set(field, &table)?;
            Ok(table)
        }
    }
}

/*
    Registers a class-specific field getter without stealing the name from
    other classes: outside `class_name` the generic property path is used
    unchanged. Several service members share a name with a property of an
    unrelated class (Path.Status vs AdPortal.Status, Lighting.Brightness vs
    Beam.Brightness, Tween.Instance vs AccessoryDescription.Instance, ...),
    and userdata fields are stored per name, so the fallback is required.
*/
fn add_field_with_fallback<F, R, G>(
    f: &mut F,
    class_name: &'static str,
    member: &'static str,
    getter: G,
) where
    F: LuaUserDataFields<Instance>,
    R: IntoLua,
    G: 'static + Fn(&Lua, &Instance) -> LuaResult<R>,
{
    f.add_field_method_get(member, move |lua, this| {
        base::ensure_not_destroyed(this)?;
        if this.is_a(class_name) {
            Ok(getter(lua, this)?.into_lua(lua)?)
        } else {
            humanoid::generic_property_get(lua, this, member)
        }
    });
}

fn instance_state_key(this: &Instance) -> String {
    format!("{}:{}", this.dom_id, this.dom_ref)
}

fn dom_state_key(this: &Instance) -> String {
    this.dom_id.to_string()
}

/*
    Properties whose engine default is missing from the bundled reflection
    database (or malformed there) are served here: the stored value wins,
    the engine default is the fallback.
*/
#[derive(Clone, Copy)]
enum DefaultValue {
    Number(f64),
    Bool(bool),
    Text(&'static str),
    EnumItem(&'static str, &'static str),
}

fn default_value_to_lua(lua: &Lua, default: DefaultValue) -> LuaResult<LuaValue> {
    match default {
        DefaultValue::Number(number) => Ok(LuaValue::Number(number)),
        DefaultValue::Bool(value) => Ok(LuaValue::Boolean(value)),
        DefaultValue::Text(text) => Ok(LuaValue::String(lua.create_string(text)?)),
        DefaultValue::EnumItem(family, name) => enum_value(lua, family, name),
    }
}

fn add_default_value_field<F: LuaUserDataFields<Instance>>(
    f: &mut F,
    class_name: &'static str,
    member: &'static str,
    default: DefaultValue,
) {
    add_field_with_fallback(f, class_name, member, move |lua, this| {
        match this.get_property(member) {
            Some(value) => Ok(LuaValue::dom_value_to_lua(lua, &value)?),
            None => default_value_to_lua(lua, default),
        }
    });
}

/* ================================================================== */
/* Argument helpers                                                   */
/* ================================================================== */

fn arg_at(values: &[LuaValue], index: usize) -> LuaValue {
    values
        .get(index.saturating_sub(1))
        .cloned()
        .unwrap_or(LuaValue::Nil)
}

fn arg_type_name(value: &LuaValue) -> &'static str {
    match value {
        LuaValue::Nil => "nil",
        LuaValue::Boolean(_) => "boolean",
        LuaValue::Number(_) | LuaValue::Integer(_) => "number",
        LuaValue::String(_) => "string",
        LuaValue::Table(_) => "table",
        LuaValue::Function(_) => "function",
        LuaValue::Thread(_) => "thread",
        LuaValue::UserData(_) | LuaValue::LightUserData(_) => "userdata",
        _ => "value",
    }
}

fn argument_error(index: usize, member: &str, expected: &str, got: &LuaValue) -> LuaError {
    LuaError::RuntimeError(format!(
        "invalid argument #{index} to '{member}' ({expected} expected, got {})",
        arg_type_name(got)
    ))
}

fn string_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    match arg_at(values, index) {
        LuaValue::String(text) => Ok(text.to_string_lossy()),
        other => Err(argument_error(index, member, "string", &other)),
    }
}

fn optional_string_arg(
    values: &[LuaValue],
    index: usize,
    member: &str,
    default: &str,
) -> LuaResult<String> {
    match arg_at(values, index) {
        LuaValue::Nil => Ok(default.to_string()),
        LuaValue::String(text) => Ok(text.to_string_lossy()),
        other => Err(argument_error(index, member, "string", &other)),
    }
}

fn number_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<f64> {
    match arg_at(values, index) {
        LuaValue::Number(number) => Ok(number),
        LuaValue::Integer(integer) => Ok(integer as f64),
        other => Err(argument_error(index, member, "number", &other)),
    }
}

fn optional_number_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<Option<f64>> {
    match arg_at(values, index) {
        LuaValue::Nil => Ok(None),
        LuaValue::Number(number) => Ok(Some(number)),
        LuaValue::Integer(integer) => Ok(Some(integer as f64)),
        other => Err(argument_error(index, member, "number", &other)),
    }
}

fn bool_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<bool> {
    match arg_at(values, index) {
        LuaValue::Boolean(value) => Ok(value),
        other => Err(argument_error(index, member, "boolean", &other)),
    }
}

fn optional_bool_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<Option<bool>> {
    match arg_at(values, index) {
        LuaValue::Nil => Ok(None),
        LuaValue::Boolean(value) => Ok(Some(value)),
        other => Err(argument_error(index, member, "boolean", &other)),
    }
}

fn function_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<LuaFunction> {
    match arg_at(values, index) {
        LuaValue::Function(function) => Ok(function),
        other => Err(argument_error(index, member, "function", &other)),
    }
}

fn table_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<LuaTable> {
    match arg_at(values, index) {
        LuaValue::Table(table) => Ok(table),
        other => Err(argument_error(index, member, "table", &other)),
    }
}

fn instance_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<Instance> {
    match arg_at(values, index) {
        LuaValue::UserData(userdata) => {
            let borrowed = userdata.borrow::<Instance>();
            match borrowed {
                Ok(instance) => Ok(*instance),
                Err(_) => Err(LuaError::RuntimeError(format!(
                    "invalid argument #{index} to '{member}' (Instance expected, got userdata)"
                ))),
            }
        }
        other => Err(argument_error(index, member, "Instance", &other)),
    }
}

fn enum_arg(values: &[LuaValue], index: usize, member: &str, family: &str) -> LuaResult<EnumItem> {
    match arg_at(values, index) {
        LuaValue::UserData(userdata) => {
            let borrowed = userdata.borrow::<EnumItem>();
            match borrowed {
                Ok(item) if item.parent.desc.name == family => Ok(item.clone()),
                Ok(item) => Err(LuaError::RuntimeError(format!(
                    "invalid argument #{index} to '{member}' (Enum.{family} expected, got Enum.{})",
                    item.parent.desc.name
                ))),
                Err(_) => Err(LuaError::RuntimeError(format!(
                    "invalid argument #{index} to '{member}' (EnumItem expected, got userdata)"
                ))),
            }
        }
        other => Err(argument_error(index, member, "EnumItem", &other)),
    }
}

fn vector3_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<()> {
    match arg_at(values, index) {
        LuaValue::UserData(userdata) => match userdata.borrow::<LuaVector3>() {
            Ok(_) => Ok(()),
            Err(_) => Err(LuaError::RuntimeError(format!(
                "invalid argument #{index} to '{member}' (Vector3 expected, got userdata)"
            ))),
        },
        other => Err(argument_error(index, member, "Vector3", &other)),
    }
}

fn enum_value(lua: &Lua, family: &str, name: &str) -> LuaResult<LuaValue> {
    let item = EnumItem::from_enum_name_and_name(family, name)
        .ok_or_else(|| LuaError::RuntimeError(format!("Enum.{family}.{name} is not available")))?;
    enum_item_to_lua(lua, item)
}

/* ================================================================== */
/* Value copying                                                      */
/* ================================================================== */

/*
    Values handed to a data store (or a message topic) are serialized on the
    way in and back out: the engine stores a copy, so later mutation of the
    caller's table must not be visible in the store, and the value read back
    must be a fresh copy too. Supported values are the engine's serializable
    subset - nil, booleans, numbers, strings and acyclic tables.
*/
fn copy_stored_value(lua: &Lua, value: LuaValue, context: &str) -> LuaResult<LuaValue> {
    let mut path = Vec::new();
    copy_value_inner(lua, value, context, &mut path)
}

fn copy_value_inner(
    lua: &Lua,
    value: LuaValue,
    context: &str,
    path: &mut Vec<*const std::ffi::c_void>,
) -> LuaResult<LuaValue> {
    match value {
        LuaValue::Table(table) => {
            if path.len() >= 64 {
                return Err(LuaError::RuntimeError(format!(
                    "Cannot store table in {context}: table is nested too deeply"
                )));
            }
            let pointer = table.to_pointer();
            if path.contains(&pointer) {
                return Err(LuaError::RuntimeError(format!(
                    "Cannot store table with cycles in {context}"
                )));
            }
            path.push(pointer);
            let copy = lua.create_table()?;
            for pair in table.pairs::<LuaValue, LuaValue>() {
                let (key, item) = pair?;
                let key = copy_value_inner(lua, key, context, path)?;
                let item = copy_value_inner(lua, item, context, path)?;
                copy.set(key, item)?;
            }
            path.pop();
            Ok(LuaValue::Table(copy))
        }
        value @ (LuaValue::Nil
        | LuaValue::Boolean(_)
        | LuaValue::Number(_)
        | LuaValue::Integer(_)
        | LuaValue::String(_)) => Ok(value),
        LuaValue::UserData(_) => Err(LuaError::RuntimeError(format!(
            "Cannot store Instance in {context}"
        ))),
        other => Err(LuaError::RuntimeError(format!(
            "Cannot store {} in {context}",
            other.type_name()
        ))),
    }
}

/* ================================================================== */
/* RunService                                                         */
/* ================================================================== */

const RUN_SERVICE_CLASS: &str = "RunService";

fn add_run_service_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    for (member, kind) in [
        ("Heartbeat", "event:Heartbeat"),
        ("Stepped", "event:Stepped"),
        ("RenderStepped", "event:RenderStepped"),
        ("PreRender", "event:PreRender"),
        ("PreSimulation", "event:PreSimulation"),
        ("PostSimulation", "event:PostSimulation"),
        ("PreAnimation", "event:PreAnimation"),
        ("Misprediction", "event:Misprediction"),
        ("Rollback", "event:Rollback"),
    ] {
        add_field_with_fallback(f, RUN_SERVICE_CLASS, member, move |lua, this| {
            signals::get_signal(lua, *this, kind, member)
        });
    }
}

fn add_run_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    // Sol runs scripts in a single non-Studio process, modelled on a game
    // server: the client-only halves of the engine are absent.
    add_class_restricted_method(m, RUN_SERVICE_CLASS, "IsClient", |_, _, ()| Ok(false));
    add_class_restricted_method(m, RUN_SERVICE_CLASS, "IsServer", |_, _, ()| Ok(true));
    add_class_restricted_method(m, RUN_SERVICE_CLASS, "IsStudio", |_, _, ()| Ok(false));
    add_class_restricted_method(m, RUN_SERVICE_CLASS, "IsEdit", |_, _, ()| Ok(false));
    add_class_restricted_method(m, RUN_SERVICE_CLASS, "IsRunMode", |_, _, ()| Ok(false));
    add_class_restricted_method(m, RUN_SERVICE_CLASS, "IsRunning", |_, _, ()| Ok(true));
    add_class_restricted_method(m, RUN_SERVICE_CLASS, "IsResimulating", |_, _, ()| Ok(false));
    add_class_restricted_method(
        m,
        RUN_SERVICE_CLASS,
        "BindToRenderStep",
        run_bind_to_render_step,
    );
    add_class_restricted_method(
        m,
        RUN_SERVICE_CLASS,
        "UnbindFromRenderStep",
        run_unbind_from_render_step,
    );
}

fn run_bindings(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    state_slot(lua, &format!("run_bindings:{}", instance_state_key(this)))
}

/*
    There is no render loop in Sol, so bound render-step callbacks are stored
    (validated, ordered by priority) but never invoked. The bindings table
    keeps them alive for `UnbindFromRenderStep` and for future schedulers.
*/
fn run_bind_to_render_step(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let name = string_arg(&values, 1, "BindToRenderStep")?;
    if name.is_empty() {
        return Err(LuaError::RuntimeError(
            "invalid argument #1 to 'BindToRenderStep' (name cannot be empty)".to_string(),
        ));
    }
    let priority = number_arg(&values, 2, "BindToRenderStep")?;
    let callback = function_arg(&values, 3, "BindToRenderStep")?;

    let bindings = run_bindings(lua, this)?;
    let entry = lua.create_table()?;
    entry.set("priority", priority)?;
    entry.set("callback", callback)?;
    bindings.set(name, entry)?;
    Ok(())
}

fn run_unbind_from_render_step(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let name = string_arg(&values, 1, "UnbindFromRenderStep")?;
    let bindings = run_bindings(lua, this)?;
    bindings.set(name, LuaValue::Nil)?;
    Ok(())
}

/* ================================================================== */
/* TweenService / Tween                                               */
/* ================================================================== */

const TWEEN_SERVICE_CLASS: &str = "TweenService";
const TWEEN_BASE_CLASS: &str = "TweenBase";

fn add_tween_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    // PlaybackState is a reflected TweenBase property: it is stored on the
    // instance and read through the normal property path, so the Sound
    // PlaybackState field registered in humanoid.rs is not shadowed.
    add_field_with_fallback(f, TWEEN_BASE_CLASS, "Completed", |lua, this| {
        signals::get_signal(lua, *this, "event:Completed", "Completed")
    });
    add_field_with_fallback(f, "Tween", "Instance", tween_target);
    add_field_with_fallback(f, "Tween", "TweenInfo", tween_info);
}

fn add_tween_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(m, TWEEN_SERVICE_CLASS, "Create", tween_service_create);
    add_class_restricted_method(m, TWEEN_SERVICE_CLASS, "GetValue", tween_service_get_value);
    add_class_restricted_method(
        m,
        TWEEN_SERVICE_CLASS,
        "GetValueFromTweenInfo",
        tween_service_get_value_from_info,
    );
}

fn tween_state(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    state_slot(lua, &format!("tween:{}", instance_state_key(this)))
}

fn tween_service_create(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let target = instance_arg(&values, 1, "Create")?;

    match arg_at(&values, 2) {
        LuaValue::UserData(ref userdata) => {
            userdata.borrow::<TweenInfo>()?;
        }
        ref other => {
            return Err(argument_error(2, "Create", "TweenInfo", other));
        }
    }
    let info = arg_at(&values, 2);

    let properties = table_arg(&values, 3, "Create")?;
    base::ensure_not_destroyed(&target)?;

    // The engine validates the whole property table when the tween is
    // created, not when it is played.
    let entries = lua.create_table()?;
    let mut count = 0usize;
    for pair in properties.pairs::<LuaValue, LuaValue>() {
        let (key, value) = pair?;
        let name = match key {
            LuaValue::String(text) => text.to_string_lossy(),
            other => {
                return Err(LuaError::RuntimeError(format!(
                    "invalid argument #3 to 'Create' (table key must be a string, got {})",
                    arg_type_name(&other)
                )));
            }
        };
        humanoid::generic_property_get(lua, &target, &name)?;
        count += 1;
        let entry = lua.create_table()?;
        entry.set("name", name)?;
        entry.set("value", value)?;
        entries.set(count, entry)?;
    }

    let tween = Instance::new_in_dom(this.dom_id, "Tween");
    tween.set_parent(Some(*this));
    let slot = tween_state(lua, &tween)?;
    slot.set("target", instance_to_lua(lua, target)?)?;
    slot.set("info", info)?;
    slot.set("props", entries)?;
    set_tween_playback_state(lua, &tween, "Begin")?;
    instance_to_lua(lua, tween)
}

/*
    Play / Pause / Cancel exist on TweenBase, but Play and Pause already have
    native implementations for Sound in humanoid.rs, and native method names
    are global to the Instance userdata - a second registration replaces the
    first. These late dispatchers are registered after humanoid.rs (see
    mod.rs): they serve TweenBase directly and reproduce the Sound behaviour
    for Sound instances, reading and writing the same runtime state table
    (`__sol_humanoid_runtime`) so the Sound fields in humanoid.rs keep
    agreeing.
*/
pub fn add_late_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    m.add_method("Play", late_play);
    m.add_method("Pause", late_pause);
    m.add_method("Cancel", late_cancel);
}

fn late_play(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    base::ensure_not_destroyed(this)?;
    if this.is_a(TWEEN_BASE_CLASS) {
        tween_base_play(lua, this)
    } else if this.is_a("Sound") {
        sound_play_fallback(lua, this)
    } else {
        Err(invalid_member(this, "Play"))
    }
}

fn late_pause(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    base::ensure_not_destroyed(this)?;
    if this.is_a(TWEEN_BASE_CLASS) {
        tween_base_pause(lua, this)
    } else if this.is_a("Sound") {
        sound_pause_fallback(lua, this)
    } else {
        Err(invalid_member(this, "Pause"))
    }
}

fn late_cancel(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    base::ensure_not_destroyed(this)?;
    if this.is_a(TWEEN_BASE_CLASS) {
        tween_base_cancel(lua, this)
    } else {
        Err(invalid_member(this, "Cancel"))
    }
}

/* ---------------- Sound compatibility for the shared Play/Pause names ---- */

fn sound_runtime_state(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    let runtime: LuaTable = match lua.named_registry_value::<LuaTable>("__sol_humanoid_runtime") {
        Ok(table) => table,
        Err(_) => {
            let table = lua.create_table()?;
            lua.set_named_registry_value("__sol_humanoid_runtime", &table)?;
            table
        }
    };
    let key = format!("{}:{}", this.dom_id, this.dom_ref);
    match runtime.get::<LuaTable>(key.as_str()) {
        Ok(state) => Ok(state),
        Err(_) => {
            let state = lua.create_table()?;
            runtime.set(key.as_str(), &state)?;
            Ok(state)
        }
    }
}

fn sound_is_playing(this: &Instance) -> bool {
    matches!(this.get_property("Playing"), Some(DomValue::Bool(true)))
}

fn sound_set_playing(lua: &Lua, this: &Instance, playing: bool) -> LuaResult<()> {
    if sound_is_playing(this) == playing {
        return Ok(());
    }
    this.set_property("Playing", DomValue::Bool(playing));
    signals::fire_property_changed(lua, *this, "Playing");
    Ok(())
}

fn sound_play_fallback(lua: &Lua, this: &Instance) -> LuaResult<()> {
    let state = sound_runtime_state(lua, this)?;
    let paused = state.get::<bool>("sound_paused").unwrap_or(false);
    if sound_is_playing(this) && !paused {
        return Ok(());
    }
    state.set("sound_paused", false)?;
    state.set("sound_state", "Playing")?;
    sound_set_playing(lua, this, true)?;
    signals::fire(lua, *this, "event:Played", &[]);
    Ok(())
}

fn sound_pause_fallback(lua: &Lua, this: &Instance) -> LuaResult<()> {
    let state = sound_runtime_state(lua, this)?;
    let paused = state.get::<bool>("sound_paused").unwrap_or(false);
    if paused || !sound_is_playing(this) {
        return Ok(());
    }
    state.set("sound_paused", true)?;
    state.set("sound_state", "Paused")?;
    sound_set_playing(lua, this, false)?;
    signals::fire(lua, *this, "event:Paused", &[]);
    Ok(())
}

fn tween_target(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    let slot = tween_state(lua, this)?;
    slot.get::<LuaValue>("target")
}

fn tween_info(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    let slot = tween_state(lua, this)?;
    slot.get::<LuaValue>("info")
}

fn tween_playback_state_name(this: &Instance) -> String {
    match this.get_property("PlaybackState") {
        Some(DomValue::EnumItem(item)) => {
            EnumItem::from_enum_name_and_value("PlaybackState", item.value)
                .map(|item| item.name)
                .unwrap_or_else(|| "Begin".to_string())
        }
        _ => "Begin".to_string(),
    }
}

fn set_tween_playback_state(lua: &Lua, this: &Instance, state: &str) -> LuaResult<()> {
    let item = EnumItem::from_enum_name_and_name("PlaybackState", state).ok_or_else(|| {
        LuaError::RuntimeError(format!("Enum.PlaybackState.{state} is not available"))
    })?;
    this.set_property("PlaybackState", DomValue::EnumItem(item.into()));
    signals::fire_property_changed(lua, *this, "PlaybackState");
    Ok(())
}

fn fire_tween_completed(lua: &Lua, this: &Instance, state: &str) -> LuaResult<()> {
    let value = enum_value(lua, "PlaybackState", state)?;
    signals::fire(lua, *this, "event:Completed", &[value]);
    Ok(())
}

/*
    Without a frame scheduler a tween cannot interpolate over time, so
    `Play` jumps to the goal: every goal property is applied through the
    normal property setter (so conversions, read-only checks and Changed
    signals behave exactly like direct assignment), the playback state
    becomes `Completed`, and `Completed` fires once. This is deterministic
    and keeps scripts that wait on `Tween.Completed` moving.
*/
fn tween_base_play(lua: &Lua, this: &Instance) -> LuaResult<()> {
    let slot = tween_state(lua, this)?;
    let target_value: LuaValue = slot.get("target")?;
    let target = match target_value {
        LuaValue::UserData(userdata) => *userdata.borrow::<Instance>()?,
        _ => {
            return Err(LuaError::RuntimeError(
                "Tween target has been destroyed".to_string(),
            ));
        }
    };
    base::ensure_not_destroyed(&target)?;

    let props: LuaTable = slot.get("props")?;
    for pair in props.sequence_values::<LuaTable>() {
        let entry = pair?;
        let name: String = entry.get("name")?;
        let value: LuaValue = entry.get("value")?;
        humanoid::generic_property_set(lua, &target, &name, value)?;
    }

    set_tween_playback_state(lua, this, "Completed")?;
    fire_tween_completed(lua, this, "Completed")
}

fn tween_base_pause(lua: &Lua, this: &Instance) -> LuaResult<()> {
    let state = tween_playback_state_name(this);
    if state == "Completed" || state == "Cancelled" {
        return Ok(());
    }
    set_tween_playback_state(lua, this, "Paused")
}

fn tween_base_cancel(lua: &Lua, this: &Instance) -> LuaResult<()> {
    if tween_playback_state_name(this) == "Cancelled" {
        return Ok(());
    }
    set_tween_playback_state(lua, this, "Cancelled")?;
    fire_tween_completed(lua, this, "Cancelled")
}

fn tween_service_get_value(_lua: &Lua, _this: &Instance, args: LuaMultiValue) -> LuaResult<f32> {
    let values = args.into_vec();
    let alpha = number_arg(&values, 1, "GetValue")? as f32;
    let style = enum_arg(&values, 2, "GetValue", "EasingStyle")?;
    let direction = enum_arg(&values, 3, "GetValue", "EasingDirection")?;
    Ok(ease_alpha(
        alpha,
        style.name.as_str(),
        direction.name.as_str(),
    ))
}

fn tween_service_get_value_from_info(
    _lua: &Lua,
    _this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<f32> {
    let values = args.into_vec();
    let info = match arg_at(&values, 1) {
        LuaValue::UserData(userdata) => userdata.borrow::<TweenInfo>()?.clone(),
        other => {
            return Err(argument_error(
                1,
                "GetValueFromTweenInfo",
                "TweenInfo",
                &other,
            ));
        }
    };
    let alpha = number_arg(&values, 2, "GetValueFromTweenInfo")? as f32;
    Ok(ease_alpha(
        alpha,
        info.easing_style.name.as_str(),
        info.easing_direction.name.as_str(),
    ))
}

/*
    Penner easing equations (Robert Penner, 2001), with b = 0, c = 1, d = 1
    as used by TweenService. The result stays in single precision because
    the engine evaluates these as floats.
*/
fn ease_alpha(alpha: f32, style: &str, direction: &str) -> f32 {
    let t = f64::from(alpha.clamp(0.0, 1.0));
    let value = match direction {
        "In" => ease_in(style, t),
        "Out" => ease_out(style, t),
        "InOut" => ease_in_out(style, t),
        _ => t,
    };
    value as f32
}

fn ease_in(style: &str, t: f64) -> f64 {
    match style {
        "Sine" => 1.0 - (t * std::f64::consts::FRAC_PI_2).cos(),
        "Quad" => t * t,
        "Cubic" => t * t * t,
        "Quart" => t * t * t * t,
        "Quint" => t * t * t * t * t,
        "Expo" => {
            if t == 0.0 {
                0.0
            } else {
                2f64.powf(10.0 * (t - 1.0))
            }
        }
        "Circ" => 1.0 - (1.0 - t * t).sqrt(),
        "Back" => {
            const S: f64 = 1.70158;
            t * t * ((S + 1.0) * t - S)
        }
        "Elastic" => {
            if t == 0.0 || t == 1.0 {
                t
            } else {
                let p = 0.3;
                let s = p / 4.0;
                2f64.powf(10.0 * (t - 1.0))
                    * ((t - 1.0 - s) * (2.0 * std::f64::consts::PI) / p).sin()
            }
        }
        "Bounce" => 1.0 - ease_bounce_out(1.0 - t),
        _ => t,
    }
}

fn ease_out(style: &str, t: f64) -> f64 {
    match style {
        "Sine" => (t * std::f64::consts::FRAC_PI_2).sin(),
        "Quad" => -(t * (t - 2.0)),
        "Cubic" => {
            let u = t - 1.0;
            u * u * u + 1.0
        }
        "Quart" => {
            let u = t - 1.0;
            -(u * u * u * u - 1.0)
        }
        "Quint" => {
            let u = t - 1.0;
            u * u * u * u * u + 1.0
        }
        "Expo" => {
            if t == 1.0 {
                1.0
            } else {
                1.0 - 2f64.powf(-10.0 * t)
            }
        }
        "Circ" => (1.0 - (t - 1.0) * (t - 1.0)).sqrt(),
        "Back" => {
            const S: f64 = 1.70158;
            let u = t - 1.0;
            u * u * ((S + 1.0) * u + S) + 1.0
        }
        "Elastic" => {
            if t == 0.0 || t == 1.0 {
                t
            } else {
                let p = 0.3;
                let s = p / 4.0;
                2f64.powf(-10.0 * t) * ((t - s) * (2.0 * std::f64::consts::PI) / p).sin() + 1.0
            }
        }
        "Bounce" => ease_bounce_out(t),
        _ => t,
    }
}

fn ease_in_out(style: &str, t: f64) -> f64 {
    match style {
        "Sine" => -((std::f64::consts::PI * t).cos() - 1.0) / 2.0,
        "Quad" => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                let u = t - 1.0;
                -2.0 * u * u + 1.0
            }
        }
        "Cubic" => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                let u = t - 1.0;
                4.0 * u * u * u + 1.0
            }
        }
        "Quart" => {
            if t < 0.5 {
                8.0 * t * t * t * t
            } else {
                let u = t - 1.0;
                -8.0 * u * u * u * u + 1.0
            }
        }
        "Quint" => {
            if t < 0.5 {
                16.0 * t * t * t * t * t
            } else {
                let u = t - 1.0;
                16.0 * u * u * u * u * u + 1.0
            }
        }
        "Expo" => {
            if t == 0.0 {
                0.0
            } else if t == 1.0 {
                1.0
            } else if t < 0.5 {
                0.5 * 2f64.powf(20.0 * t - 10.0)
            } else {
                0.5 * (2.0 - 2f64.powf(-20.0 * t + 10.0))
            }
        }
        "Circ" => {
            if t < 0.5 {
                0.5 * (1.0 - (1.0 - 4.0 * t * t).sqrt())
            } else {
                let u = 2.0 * t - 2.0;
                0.5 * ((1.0 - u * u).sqrt() + 1.0)
            }
        }
        "Back" => {
            const S: f64 = 1.70158 * 1.525;
            if t < 0.5 {
                let u = 2.0 * t;
                0.5 * (u * u * ((S + 1.0) * u - S))
            } else {
                let u = 2.0 * t - 2.0;
                0.5 * (u * u * ((S + 1.0) * u + S) + 2.0)
            }
        }
        "Elastic" => {
            if t == 0.0 {
                0.0
            } else if t == 1.0 {
                1.0
            } else {
                let p = 0.3 * 1.5;
                let s = p / (2.0 * std::f64::consts::PI) * (1.0f64).asin();
                if t < 0.5 {
                    let u = 2.0 * t - 1.0;
                    -0.5 * 2f64.powf(10.0 * u) * ((u - s) * (2.0 * std::f64::consts::PI) / p).sin()
                } else {
                    let u = 2.0 * t - 1.0;
                    0.5 * 2f64.powf(-10.0 * u) * ((u - s) * (2.0 * std::f64::consts::PI) / p).sin()
                        + 0.5
                }
            }
        }
        "Bounce" => {
            if t < 0.5 {
                0.5 * (1.0 - ease_bounce_out(1.0 - 2.0 * t))
            } else {
                0.5 * ease_bounce_out(2.0 * t - 1.0) + 0.5
            }
        }
        _ => t,
    }
}

fn ease_bounce_out(t: f64) -> f64 {
    if t < 1.0 / 2.75 {
        7.5625 * t * t
    } else if t < 2.0 / 2.75 {
        let u = t - 1.5 / 2.75;
        7.5625 * u * u + 0.75
    } else if t < 2.5 / 2.75 {
        let u = t - 2.25 / 2.75;
        7.5625 * u * u + 0.9375
    } else {
        let u = t - 2.625 / 2.75;
        7.5625 * u * u + 0.984375
    }
}

/* ================================================================== */
/* PhysicsService                                                     */
/* ================================================================== */

const PHYSICS_SERVICE_CLASS: &str = "PhysicsService";

fn add_physics_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "RegisterCollisionGroup",
        physics_register_collision_group,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "UnregisterCollisionGroup",
        physics_unregister_collision_group,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "IsCollisionGroupRegistered",
        physics_is_collision_group_registered,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "GetRegisteredCollisionGroups",
        physics_get_registered_collision_groups,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "GetCollisionGroups",
        physics_get_collision_groups,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "GetMaxCollisionGroups",
        |_, _, ()| Ok(MAX_COLLISION_GROUPS),
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "SetPartCollisionGroup",
        physics_set_part_collision_group,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "CollisionGroupContainsPart",
        physics_collision_group_contains_part,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "CollisionGroupSetCollidable",
        physics_collision_group_set_collidable,
    );
    add_class_restricted_method(
        m,
        PHYSICS_SERVICE_CLASS,
        "CollisionGroupsAreCollidable",
        physics_collision_groups_are_collidable,
    );
}

/*
    Collision groups are stored per document, like the engine's per-place
    physics settings. `Default` always exists with id 0 and an all-ones
    mask; every other group gets the next id and starts colliding with
    everything. Masks are 32-bit sets: bit N set means "collides with
    group id N".
*/
fn physics_groups(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    let slot = state_slot(lua, &format!("physics:{}", dom_state_key(this)))?;
    if !matches!(slot.get::<LuaValue>("groups"), Ok(LuaValue::Table(_))) {
        let groups = lua.create_table()?;
        let order = lua.create_table()?;
        let default = lua.create_table()?;
        default.set("id", 0.0)?;
        default.set("mask", f64::from(u32::MAX))?;
        groups.set("Default", default)?;
        order.set(1, "Default")?;
        slot.set("groups", groups)?;
        slot.set("order", order)?;
        slot.set("next_id", 1.0)?;
    }
    Ok(slot)
}

fn collision_group_name_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    let name = string_arg(values, index, member)?;
    if name.is_empty() {
        return Err(LuaError::RuntimeError(
            "Collision group name cannot be empty".to_string(),
        ));
    }
    if name.len() > MAX_COLLISION_GROUP_NAME_LENGTH {
        return Err(LuaError::RuntimeError(format!(
            "Collision group name cannot be longer than {MAX_COLLISION_GROUP_NAME_LENGTH} characters"
        )));
    }
    Ok(name)
}

fn collision_groups_table(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    let slot = physics_groups(lua, this)?;
    slot.get("groups")
}

fn require_collision_group(groups: &LuaTable, name: &str) -> LuaResult<()> {
    if groups.contains_key(name)? {
        Ok(())
    } else {
        Err(LuaError::RuntimeError(format!(
            "Collision group '{name}' is not registered"
        )))
    }
}

fn physics_register_collision_group(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<()> {
    let values = args.into_vec();
    let name = collision_group_name_arg(&values, 1, "RegisterCollisionGroup")?;
    let slot = physics_groups(lua, this)?;
    let groups: LuaTable = slot.get("groups")?;
    if groups.contains_key(name.as_str())? {
        return Err(LuaError::RuntimeError(format!(
            "Collision group '{name}' already exists"
        )));
    }
    let next_id = slot.get::<f64>("next_id").unwrap_or(1.0) as u32;
    if next_id >= MAX_COLLISION_GROUPS {
        return Err(LuaError::RuntimeError(format!(
            "Cannot register collision group: the maximum of {MAX_COLLISION_GROUPS} collision groups has been reached"
        )));
    }
    let record = lua.create_table()?;
    record.set("id", f64::from(next_id))?;
    record.set("mask", f64::from(u32::MAX))?;
    groups.set(name.as_str(), record)?;
    let order: LuaTable = slot.get("order")?;
    let length = order.raw_len();
    order.set(length + 1, name)?;
    slot.set("next_id", f64::from(next_id + 1))?;
    Ok(())
}

fn physics_unregister_collision_group(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<()> {
    let values = args.into_vec();
    let name = collision_group_name_arg(&values, 1, "UnregisterCollisionGroup")?;
    if name == "Default" {
        return Err(LuaError::RuntimeError(
            "Cannot unregister the default collision group".to_string(),
        ));
    }
    let slot = physics_groups(lua, this)?;
    let groups: LuaTable = slot.get("groups")?;
    require_collision_group(&groups, &name)?;
    groups.set(name.as_str(), LuaValue::Nil)?;

    let order: LuaTable = slot.get("order")?;
    let mut remaining = Vec::new();
    for pair in order.sequence_values::<String>() {
        let existing = pair?;
        if existing != name {
            remaining.push(existing);
        }
    }
    let fresh = lua.create_table()?;
    for (index, existing) in remaining.into_iter().enumerate() {
        fresh.set(index + 1, existing)?;
    }
    slot.set("order", fresh)?;
    Ok(())
}

fn physics_is_collision_group_registered(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<bool> {
    let values = args.into_vec();
    let name = string_arg(&values, 1, "IsCollisionGroupRegistered")?;
    let groups = collision_groups_table(lua, this)?;
    groups.contains_key(name)
}

fn physics_get_registered_collision_groups(
    lua: &Lua,
    this: &Instance,
    (): (),
) -> LuaResult<LuaValue> {
    let slot = physics_groups(lua, this)?;
    let groups: LuaTable = slot.get("groups")?;
    let order: LuaTable = slot.get("order")?;
    let out = lua.create_table()?;
    let mut index = 0usize;
    for pair in order.sequence_values::<String>() {
        let name = pair?;
        let record: LuaTable = groups.get(name.as_str())?;
        index += 1;
        let entry = lua.create_table()?;
        entry.set("name", name)?;
        entry.set("mask", record.get::<f64>("mask")?)?;
        out.set(index, entry)?;
    }
    Ok(LuaValue::Table(out))
}

fn physics_get_collision_groups(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    let slot = physics_groups(lua, this)?;
    let groups: LuaTable = slot.get("groups")?;
    let order: LuaTable = slot.get("order")?;
    let out = lua.create_table()?;
    let mut index = 0usize;
    for pair in order.sequence_values::<String>() {
        let name = pair?;
        let record: LuaTable = groups.get(name.as_str())?;
        index += 1;
        let entry = lua.create_table()?;
        entry.set("name", name)?;
        entry.set("id", record.get::<f64>("id")?)?;
        entry.set("mask", record.get::<f64>("mask")?)?;
        out.set(index, entry)?;
    }
    Ok(LuaValue::Table(out))
}

fn physics_set_part_collision_group(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<()> {
    let values = args.into_vec();
    let part = instance_arg(&values, 1, "SetPartCollisionGroup")?;
    if !part.is_a("BasePart") {
        return Err(LuaError::RuntimeError(
            "invalid argument #1 to 'SetPartCollisionGroup' (BasePart expected, got Instance)"
                .to_string(),
        ));
    }
    let name = collision_group_name_arg(&values, 2, "SetPartCollisionGroup")?;
    let groups = collision_groups_table(lua, this)?;
    require_collision_group(&groups, &name)?;
    let value = lua.create_string(&name)?;
    humanoid::generic_property_set(lua, &part, "CollisionGroup", LuaValue::String(value))
}

fn physics_collision_group_contains_part(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<bool> {
    let values = args.into_vec();
    let name = collision_group_name_arg(&values, 1, "CollisionGroupContainsPart")?;
    let part = instance_arg(&values, 2, "CollisionGroupContainsPart")?;
    let groups = collision_groups_table(lua, this)?;
    require_collision_group(&groups, &name)?;
    let current = humanoid::generic_property_get(lua, &part, "CollisionGroup")?;
    Ok(match current {
        LuaValue::String(text) => text.to_string_lossy() == name,
        _ => false,
    })
}

fn mask_of(record: &LuaTable) -> LuaResult<u32> {
    Ok(record.get::<f64>("mask")? as u32)
}

fn id_of(record: &LuaTable) -> LuaResult<u32> {
    Ok(record.get::<f64>("id")? as u32)
}

fn physics_collision_group_set_collidable(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<()> {
    let values = args.into_vec();
    let name1 = collision_group_name_arg(&values, 1, "CollisionGroupSetCollidable")?;
    let name2 = collision_group_name_arg(&values, 2, "CollisionGroupSetCollidable")?;
    let collidable = bool_arg(&values, 3, "CollisionGroupSetCollidable")?;
    let groups = collision_groups_table(lua, this)?;
    require_collision_group(&groups, &name1)?;
    require_collision_group(&groups, &name2)?;

    let record1: LuaTable = groups.get(name1.as_str())?;
    let record2: LuaTable = groups.get(name2.as_str())?;
    let id1 = id_of(&record1)?;
    let id2 = id_of(&record2)?;
    let mask1 = mask_of(&record1)?;
    let mask2 = mask_of(&record2)?;
    let (new1, new2) = if collidable {
        (mask1 | (1u32 << id2), mask2 | (1u32 << id1))
    } else {
        (mask1 & !(1u32 << id2), mask2 & !(1u32 << id1))
    };
    record1.set("mask", f64::from(new1))?;
    record2.set("mask", f64::from(new2))?;
    Ok(())
}

fn physics_collision_groups_are_collidable(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<bool> {
    let values = args.into_vec();
    let name1 = collision_group_name_arg(&values, 1, "CollisionGroupsAreCollidable")?;
    let name2 = collision_group_name_arg(&values, 2, "CollisionGroupsAreCollidable")?;
    let groups = collision_groups_table(lua, this)?;
    // The engine answers true when either group is unregistered.
    if !groups.contains_key(name1.as_str())? || !groups.contains_key(name2.as_str())? {
        return Ok(true);
    }
    let record1: LuaTable = groups.get(name1.as_str())?;
    let record2: LuaTable = groups.get(name2.as_str())?;
    let id2 = id_of(&record2)?;
    Ok(((mask_of(&record1)? >> id2) & 1) == 1)
}

/* ================================================================== */
/* PathfindingService / Path                                          */
/* ================================================================== */

const PATHFINDING_SERVICE_CLASS: &str = "PathfindingService";
const PATH_CLASS: &str = "Path";

fn add_pathfinding_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    add_field_with_fallback(f, PATH_CLASS, "Status", path_status);
    for (member, kind) in [
        ("Blocked", "event:Blocked"),
        ("Unblocked", "event:Unblocked"),
    ] {
        add_field_with_fallback(f, PATH_CLASS, member, move |lua, this| {
            signals::get_signal(lua, *this, kind, member)
        });
    }
}

fn add_pathfinding_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        PATHFINDING_SERVICE_CLASS,
        "CreatePath",
        pathfinding_create_path,
    );
    add_class_restricted_method(
        m,
        PATHFINDING_SERVICE_CLASS,
        "FindPathAsync",
        pathfinding_deprecated,
    );
    add_class_restricted_method(
        m,
        PATHFINDING_SERVICE_CLASS,
        "ComputeRawPathAsync",
        pathfinding_deprecated,
    );
    add_class_restricted_method(
        m,
        PATHFINDING_SERVICE_CLASS,
        "ComputeSmoothPathAsync",
        pathfinding_deprecated,
    );
}

fn add_path_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(m, PATH_CLASS, "ComputeAsync", path_compute_async);
    add_class_restricted_method(m, PATH_CLASS, "GetWaypoints", path_get_waypoints);
    add_class_restricted_method(
        m,
        PATH_CLASS,
        "GetPointCoordinates",
        path_get_point_coordinates,
    );
    add_class_restricted_method(
        m,
        PATH_CLASS,
        "CheckOcclusionAsync",
        path_check_occlusion_async,
    );
}

fn path_state(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    state_slot(lua, &format!("path:{}", instance_state_key(this)))
}

fn pathfinding_create_path(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    match arg_at(&values, 1) {
        LuaValue::Nil | LuaValue::Table(_) => {}
        other => return Err(argument_error(1, "CreatePath", "table", &other)),
    }
    let path = Instance::new_in_dom(this.dom_id, PATH_CLASS);
    path.set_parent(Some(*this));
    let slot = path_state(lua, &path)?;
    slot.set("status", "NoPath")?;
    slot.set("waypoints", lua.create_table()?)?;
    instance_to_lua(lua, path)
}

fn pathfinding_deprecated(_lua: &Lua, _this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    Err(LuaError::RuntimeError(
        "This method is deprecated. Use PathfindingService:CreatePath() and Path:ComputeAsync() instead"
            .to_string(),
    ))
}

fn path_status(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    let slot = path_state(lua, this)?;
    let status: String = slot.get("status").unwrap_or_else(|_| "NoPath".to_string());
    enum_value(lua, "PathStatus", &status)
}

fn path_compute_async(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    vector3_arg(&values, 1, "ComputeAsync")?;
    vector3_arg(&values, 2, "ComputeAsync")?;
    let slot = path_state(lua, this)?;
    slot.set("status", "NoPath")?;
    slot.set("waypoints", lua.create_table()?)?;
    // Sol has no navigation mesh or voxel grid to search.
    Err(LuaError::RuntimeError("No path".to_string()))
}

fn path_get_waypoints(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    let slot = path_state(lua, this)?;
    slot.get::<LuaValue>("waypoints")
}

fn path_get_point_coordinates(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    let slot = path_state(lua, this)?;
    let waypoints: LuaTable = slot.get("waypoints")?;
    let out = lua.create_table()?;
    let mut index = 0usize;
    for pair in waypoints.sequence_values::<LuaValue>() {
        let waypoint = pair?;
        let position = match waypoint {
            LuaValue::UserData(userdata) => userdata.get::<LuaValue>("Position")?,
            LuaValue::Table(table) => table.get::<LuaValue>("Position")?,
            _ => LuaValue::Nil,
        };
        index += 1;
        out.set(index, position)?;
    }
    Ok(LuaValue::Table(out))
}

fn path_check_occlusion_async(_lua: &Lua, _this: &Instance, args: LuaMultiValue) -> LuaResult<i32> {
    let values = args.into_vec();
    let _start = number_arg(&values, 1, "CheckOcclusionAsync")?;
    Ok(-1)
}

/* ================================================================== */
/* HttpService                                                        */
/* ================================================================== */

const HTTP_SERVICE_CLASS: &str = "HttpService";

fn add_http_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "GetHttpEnabled", http_get_enabled);
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "SetHttpEnabled", http_set_enabled);
    // GetAsync is shared with the data/memory stores: see add_shared_store_methods.
    // PostAsync/RequestAsync are async methods because their custom overrides
    // and @sol/net may yield - a sync Rust callback can not resume a yield.
    m.add_async_method(
        "PostAsync",
        |lua, this, args: LuaMultiValue| async move {
            if this.is_destroyed() {
                return Err(LuaError::RuntimeError(
                    "Instance has been destroyed".to_string(),
                ));
            }
            if !this.is_a(HTTP_SERVICE_CLASS) {
                return Err(LuaError::RuntimeError(format!(
                    "PostAsync is not a valid member of {}",
                    instance_error_display(&this)
                )));
            }
            http_post_async(lua, *this, args).await
        },
    );
    m.add_async_method(
        "RequestAsync",
        |lua, this, args: LuaMultiValue| async move {
            if this.is_destroyed() {
                return Err(LuaError::RuntimeError(
                    "Instance has been destroyed".to_string(),
                ));
            }
            if !this.is_a(HTTP_SERVICE_CLASS) {
                return Err(LuaError::RuntimeError(format!(
                    "RequestAsync is not a valid member of {}",
                    instance_error_display(&this)
                )));
            }
            http_request_async(lua, *this, args).await
        },
    );
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "JSONEncode", http_json_encode);
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "JSONDecode", http_json_decode);
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "JSONEncodeAsync", http_json_encode);
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "JSONDecodeAsync", http_json_decode);
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "GenerateGUID", http_generate_guid);
    add_class_restricted_method(m, HTTP_SERVICE_CLASS, "UrlEncode", http_url_encode);
}

/*
    `implementMethod` overrides registered from Lua stay authoritative even
    for members Sol implements natively: the native fallback consults the
    custom registry first, exactly like the generic property path does for
    members that are not implemented natively.
*/
fn call_custom_method(
    lua: &Lua,
    this: &Instance,
    name: &str,
    args: Vec<LuaValue>,
) -> LuaResult<Option<LuaValue>> {
    let Some(method) = InstanceRegistry::find_method(lua, this, name) else {
        return Ok(None);
    };
    let mut all = Vec::with_capacity(args.len() + 1);
    all.push(instance_to_lua(lua, *this)?);
    all.extend(args);
    method
        .call::<LuaValue>(LuaMultiValue::from_vec(all))
        .map(Some)
}

/*
    Async variant for methods whose custom override may yield (network calls).
    `call` can not resume a yield across the Rust boundary, `call_async` can.
*/
async fn call_custom_method_async(
    lua: &Lua,
    this: &Instance,
    name: &str,
    args: Vec<LuaValue>,
) -> LuaResult<Option<LuaValue>> {
    let Some(method) = InstanceRegistry::find_method(lua, this, name) else {
        return Ok(None);
    };
    let mut all = Vec::with_capacity(args.len() + 1);
    all.push(instance_to_lua(lua, *this)?);
    all.extend(args);
    method
        .call_async::<LuaValue>(LuaMultiValue::from_vec(all))
        .await
        .map(Some)
}

fn require_module(lua: &Lua, name: &str) -> LuaResult<LuaTable> {
    let require: LuaFunction = lua.globals().get("require")?;
    require.call(name)
}

fn http_enabled(lua: &Lua, this: &Instance) -> LuaResult<bool> {
    match humanoid::generic_property_get(lua, this, "HttpEnabled")? {
        LuaValue::Boolean(value) => Ok(value),
        _ => Ok(false),
    }
}

fn http_require_enabled(lua: &Lua, this: &Instance) -> LuaResult<()> {
    if http_enabled(lua, this)? {
        Ok(())
    } else {
        Err(LuaError::RuntimeError(
            "Http requests are not enabled".to_string(),
        ))
    }
}

fn http_url_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    match arg_at(values, index) {
        LuaValue::String(text) => Ok(text.to_string_lossy()),
        other => Err(argument_error(index, member, "string", &other)),
    }
}

async fn http_send(
    lua: &Lua,
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: Option<LuaTable>,
) -> LuaResult<LuaAnyUserData> {
    let net = require_module(lua, "@sol/net")?;
    let request: LuaFunction = net.get("request")?;
    let options = lua.create_table()?;
    options.set("method", method)?;
    options.set("url", url)?;
    if let Some(body) = body {
        options.set("body", body)?;
    }
    if let Some(headers) = headers {
        options.set("headers", headers)?;
    }
    // @sol/net's request is async; awaiting it here lets it yield normally.
    request.call_async(options).await
}

fn http_get_enabled(lua: &Lua, this: &Instance, (): ()) -> LuaResult<bool> {
    http_enabled(lua, this)
}

fn http_set_enabled(lua: &Lua, this: &Instance, enabled: bool) -> LuaResult<()> {
    humanoid::generic_property_set(lua, this, "HttpEnabled", enabled.into_lua(lua)?)
}

async fn http_get_async(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    if let Some(result) = call_custom_method_async(lua, this, "GetAsync", values.clone()).await? {
        return Ok(result);
    }
    let url = http_url_arg(&values, 1, "GetAsync")?;
    http_require_enabled(lua, this)?;
    let response = http_send(lua, "GET", &url, None, None).await?;
    response.get("body")
}

async fn http_post_async(lua: Lua, this: Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    if let Some(result) = call_custom_method_async(&lua, &this, "PostAsync", values.clone()).await? {
        return Ok(result);
    }
    let url = http_url_arg(&values, 1, "PostAsync")?;
    let data = string_arg(&values, 2, "PostAsync")?;
    if !matches!(arg_at(&values, 3), LuaValue::Nil) {
        enum_arg(&values, 3, "PostAsync", "HttpContentType")?;
    }
    let _ = optional_bool_arg(&values, 4, "PostAsync")?;
    let headers = match arg_at(&values, 5) {
        LuaValue::Nil => None,
        LuaValue::Table(table) => Some(table),
        other => return Err(argument_error(5, "PostAsync", "table", &other)),
    };
    http_require_enabled(&lua, &this)?;
    let response = http_send(&lua, "POST", &url, Some(&data), headers).await?;
    response.get("body")
}

async fn http_request_async(lua: Lua, this: Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    if let Some(result) =
        call_custom_method_async(&lua, &this, "RequestAsync", values.clone()).await?
    {
        return Ok(result);
    }
    let options = table_arg(&values, 1, "RequestAsync")?;
    let url = match options.get::<LuaValue>("Url")? {
        LuaValue::String(text) => text.to_string_lossy(),
        other => return Err(argument_error(1, "RequestAsync", "string", &other)),
    };
    let method = match options.get::<LuaValue>("Method")? {
        LuaValue::Nil => "GET".to_string(),
        LuaValue::String(text) => text.to_string_lossy().to_uppercase(),
        other => return Err(argument_error(1, "RequestAsync", "string", &other)),
    };
    let headers = match options.get::<LuaValue>("Headers")? {
        LuaValue::Nil => None,
        LuaValue::Table(table) => Some(table),
        other => return Err(argument_error(1, "RequestAsync", "table", &other)),
    };
    let body = match options.get::<LuaValue>("Body")? {
        LuaValue::Nil => None,
        LuaValue::String(text) => Some(text.to_string_lossy()),
        other => return Err(argument_error(1, "RequestAsync", "string", &other)),
    };
    http_require_enabled(&lua, &this)?;
    let response = http_send(&lua, &method, &url, body.as_deref(), headers).await?;
    let out = lua.create_table()?;
    out.set("Success", response.get::<bool>("ok")?)?;
    out.set("StatusCode", response.get::<u16>("statusCode")?)?;
    out.set("StatusMessage", response.get::<LuaValue>("statusMessage")?)?;
    out.set("Headers", response.get::<LuaValue>("headers")?)?;
    out.set("Body", response.get::<LuaValue>("body")?)?;
    Ok(LuaValue::Table(out))
}

fn http_json_encode(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    if let Some(result) = call_custom_method(lua, this, "JSONEncode", values.clone())? {
        return Ok(result);
    }
    let serde = require_module(lua, "@sol/serde")?;
    let encode: LuaFunction = serde.get("encode")?;
    encode.call(("json", arg_at(&values, 1)))
}

fn http_json_decode(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    if let Some(result) = call_custom_method(lua, this, "JSONDecode", values.clone())? {
        return Ok(result);
    }
    let input = string_arg(&values, 1, "JSONDecode")?;
    let serde = require_module(lua, "@sol/serde")?;
    let decode: LuaFunction = serde.get("decode")?;
    decode.call(("json", input))
}

fn http_generate_guid(_lua: &Lua, _this: &Instance, args: LuaMultiValue) -> LuaResult<String> {
    let values = args.into_vec();
    let wrap = optional_bool_arg(&values, 1, "GenerateGUID")?.unwrap_or(true);
    let guid = random_guid();
    Ok(if wrap { format!("{{{guid}}}") } else { guid })
}

fn random_guid() -> String {
    let a = rand::random::<u32>();
    let b = rand::random::<u16>();
    // Version 4 UUID: 4-bit version and 2-bit variant.
    let c = (rand::random::<u16>() & 0x0fff) | 0x4000;
    let d = (rand::random::<u16>() & 0x3fff) | 0x8000;
    let e = (u64::from(rand::random::<u32>()) << 16) | u64::from(rand::random::<u16>());
    format!("{a:08x}-{b:04x}-{c:04x}-{d:04x}-{e:012x}")
}

fn http_url_encode(_lua: &Lua, _this: &Instance, args: LuaMultiValue) -> LuaResult<String> {
    let values = args.into_vec();
    let input = string_arg(&values, 1, "UrlEncode")?;
    Ok(percent_encode(&input))
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/* ================================================================== */
/* DataStoreService / DataStore / Pages                               */
/* ================================================================== */

const DATA_STORE_SERVICE_CLASS: &str = "DataStoreService";
const GLOBAL_DATA_STORE_CLASS: &str = "GlobalDataStore";
const ORDERED_DATA_STORE_CLASS: &str = "OrderedDataStore";
const PAGES_CLASS: &str = "Pages";

fn add_data_store_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        DATA_STORE_SERVICE_CLASS,
        "GetDataStore",
        data_store_service_get_data_store,
    );
    add_class_restricted_method(
        m,
        DATA_STORE_SERVICE_CLASS,
        "GetGlobalDataStore",
        data_store_service_get_global,
    );
    add_class_restricted_method(
        m,
        DATA_STORE_SERVICE_CLASS,
        "GetOrderedDataStore",
        data_store_service_get_ordered,
    );
    add_class_restricted_method(
        m,
        DATA_STORE_SERVICE_CLASS,
        "GetRequestBudgetForRequestType",
        data_store_service_request_budget,
    );
    add_class_restricted_method(
        m,
        DATA_STORE_SERVICE_CLASS,
        "SetRateLimitForRequestType",
        data_store_service_set_rate_limit,
    );
}

fn add_global_data_store_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        GLOBAL_DATA_STORE_CLASS,
        "IncrementAsync",
        data_store_increment_async,
    );
    add_class_restricted_method(m, GLOBAL_DATA_STORE_CLASS, "OnUpdate", data_store_on_update);
    add_class_restricted_method(
        m,
        GLOBAL_DATA_STORE_CLASS,
        "BatchGetAsync",
        data_store_batch_get_async,
    );
}

fn add_ordered_data_store_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        ORDERED_DATA_STORE_CLASS,
        "GetSortedAsync",
        ordered_data_store_get_sorted,
    );
}

fn add_pages_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(m, PAGES_CLASS, "GetCurrentPage", pages_get_current_page);
    add_class_restricted_method(m, PAGES_CLASS, "AdvanceToNextPageAsync", pages_advance);
}

fn add_pages_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    add_field_with_fallback(f, PAGES_CLASS, "IsFinished", pages_is_finished);
}

fn attribute_string(this: &Instance, name: &str) -> Option<String> {
    match this.get_attribute(name) {
        Some(DomValue::String(text)) => Some(text),
        _ => None,
    }
}

/*
    Finds (or creates) the child of a service that represents one named
    backing object - a data store, memory store primitive, and so on. The
    identity is carried in attributes so repeated calls return the same
    instance, like the engine's service-side caches.
*/
fn find_or_create_child_by_tags(
    service: &Instance,
    class_name: &str,
    tags: &[(&str, &str)],
) -> Instance {
    for child in service.get_children() {
        if child.get_class_name() != class_name {
            continue;
        }
        let matches = tags
            .iter()
            .all(|(tag, value)| attribute_string(&child, tag).as_deref() == Some(*value));
        if matches {
            return child;
        }
    }
    let child = Instance::new_in_dom(service.dom_id, class_name);
    child.set_parent(Some(*service));
    child.set_name(class_name);
    for (tag, value) in tags {
        child.set_attribute(*tag, DomValue::String((*value).to_string()));
    }
    child
}

fn data_store_name_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    let name = string_arg(values, index, member)?;
    if name.is_empty() {
        return Err(LuaError::RuntimeError(
            "Data store name cannot be empty".to_string(),
        ));
    }
    if name.len() > MAX_DATA_STORE_NAME_LENGTH {
        return Err(LuaError::RuntimeError(format!(
            "Data store name cannot be longer than {MAX_DATA_STORE_NAME_LENGTH} characters"
        )));
    }
    Ok(name)
}

fn data_store_scope_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    let scope = optional_string_arg(values, index, member, "global")?;
    if scope.is_empty() {
        return Err(LuaError::RuntimeError("Scope cannot be empty".to_string()));
    }
    if scope.len() > MAX_DATA_STORE_NAME_LENGTH {
        return Err(LuaError::RuntimeError(format!(
            "Scope cannot be longer than {MAX_DATA_STORE_NAME_LENGTH} characters"
        )));
    }
    Ok(scope)
}

fn data_store_key_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    let key = string_arg(values, index, member)?;
    if key.is_empty() {
        return Err(LuaError::RuntimeError("Key cannot be empty".to_string()));
    }
    if key.len() > MAX_DATA_STORE_KEY_LENGTH {
        return Err(LuaError::RuntimeError(format!(
            "Key cannot be longer than {MAX_DATA_STORE_KEY_LENGTH} characters"
        )));
    }
    Ok(key)
}

fn data_store_service_get_data_store(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let name = data_store_name_arg(&values, 1, "GetDataStore")?;
    let scope = data_store_scope_arg(&values, 2, "GetDataStore")?;
    if let LuaValue::UserData(userdata) = arg_at(&values, 3) {
        // `options` must be a DataStoreOptions instance when given.
        let borrowed = userdata.borrow::<Instance>();
        match borrowed {
            Ok(options) if options.is_a("DataStoreOptions") => {}
            Ok(_) => {
                return Err(LuaError::RuntimeError(
                    "invalid argument #3 to 'GetDataStore' (DataStoreOptions expected, got Instance)"
                        .to_string(),
                ));
            }
            Err(_) => {
                return Err(LuaError::RuntimeError(
                    "invalid argument #3 to 'GetDataStore' (DataStoreOptions expected, got userdata)"
                        .to_string(),
                ));
            }
        }
    } else if !matches!(arg_at(&values, 3), LuaValue::Nil) {
        let other = arg_at(&values, 3);
        return Err(argument_error(
            3,
            "GetDataStore",
            "DataStoreOptions",
            &other,
        ));
    }

    let store = find_or_create_child_by_tags(
        this,
        "DataStore",
        &[
            ("DataStoreName", name.as_str()),
            ("DataStoreScope", scope.as_str()),
        ],
    );
    instance_to_lua(lua, store)
}

fn data_store_service_get_global(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    let store = find_or_create_child_by_tags(
        this,
        "DataStore",
        &[("DataStoreName", "global"), ("DataStoreScope", "global")],
    );
    instance_to_lua(lua, store)
}

fn data_store_service_get_ordered(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let name = data_store_name_arg(&values, 1, "GetOrderedDataStore")?;
    let scope = data_store_scope_arg(&values, 2, "GetOrderedDataStore")?;
    let store = find_or_create_child_by_tags(
        this,
        "OrderedDataStore",
        &[
            ("DataStoreName", name.as_str()),
            ("DataStoreScope", scope.as_str()),
        ],
    );
    instance_to_lua(lua, store)
}

fn data_store_service_request_budget(
    _lua: &Lua,
    _this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<f64> {
    let values = args.into_vec();
    let _request_type = enum_arg(
        &values,
        1,
        "GetRequestBudgetForRequestType",
        "DataStoreRequestType",
    )?;
    // No rate limiter is simulated; the engine's base budget for a
    // request type is 60 requests per minute.
    Ok(60.0)
}

fn data_store_service_set_rate_limit(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<()> {
    let values = args.into_vec();
    let request_type = enum_arg(
        &values,
        1,
        "SetRateLimitForRequestType",
        "DataStoreRequestType",
    )?;
    let base_limit = number_arg(&values, 2, "SetRateLimitForRequestType")?;
    let per_player_limit = number_arg(&values, 3, "SetRateLimitForRequestType")?;
    let slot = state_slot(lua, &format!("datastore_limits:{}", dom_state_key(this)))?;
    let limits = stored_table(lua, &slot, "limits")?;
    let entry = lua.create_table()?;
    entry.set("base", base_limit)?;
    entry.set("per_player", per_player_limit)?;
    limits.set(request_type.name.as_str(), entry)?;
    Ok(())
}

fn data_store_state(lua: &Lua, store: &Instance) -> LuaResult<LuaTable> {
    let name = attribute_string(store, "DataStoreName").unwrap_or_default();
    let scope = attribute_string(store, "DataStoreScope").unwrap_or_default();
    let slot = state_slot(
        lua,
        &format!("datastore:{}:{}:{}", store.dom_id, name, scope),
    )?;
    if !matches!(slot.get::<LuaValue>("values"), Ok(LuaValue::Table(_))) {
        slot.set("values", lua.create_table()?)?;
        slot.set("next_version", 1.0)?;
    }
    Ok(slot)
}

fn data_store_values(lua: &Lua, store: &Instance) -> LuaResult<LuaTable> {
    let slot = data_store_state(lua, store)?;
    slot.get("values")
}

fn next_data_store_version(slot: &LuaTable) -> LuaResult<String> {
    let version = slot.get::<f64>("next_version").unwrap_or(1.0) as u64;
    slot.set("next_version", (version + 1) as f64)?;
    Ok(format!("{version:016x}"))
}

fn fire_data_store_update(lua: &Lua, store: &Instance, key: &str, value: &LuaValue) {
    signals::fire(
        lua,
        *store,
        &format!("ds_update:{key}"),
        std::slice::from_ref(value),
    );
}

fn ordered_store_value_check(value: &LuaValue) -> LuaResult<()> {
    let number = match value {
        LuaValue::Integer(integer) => Some(*integer as f64),
        LuaValue::Number(number) => Some(*number),
        _ => None,
    };
    match number {
        Some(number) if number.fract() == 0.0 => Ok(()),
        _ => Err(LuaError::RuntimeError(
            "OrderedDataStore can only store integer values".to_string(),
        )),
    }
}

fn data_store_get_async(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = data_store_key_arg(&values, 1, "GetAsync")?;
    let store = data_store_values(lua, this)?;
    match store.get::<LuaValue>(key.as_str())? {
        LuaValue::Nil => Ok(LuaValue::Nil),
        value => copy_stored_value(lua, value, "DataStore"),
    }
}

fn data_store_set_async(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = data_store_key_arg(&values, 1, "SetAsync")?;
    let value = arg_at(&values, 2);
    if matches!(value, LuaValue::Nil) {
        return Err(LuaError::RuntimeError(
            "Cannot store nil in DataStore".to_string(),
        ));
    }
    if this.is_a(ORDERED_DATA_STORE_CLASS) {
        ordered_store_value_check(&value)?;
    }
    let copy = copy_stored_value(lua, value, "DataStore")?;
    let slot = data_store_state(lua, this)?;
    let store: LuaTable = slot.get("values")?;
    store.set(key.as_str(), copy.clone())?;
    let version = next_data_store_version(&slot)?;
    fire_data_store_update(lua, this, &key, &copy);
    lua.create_string(version).map(LuaValue::String)
}

fn data_store_update_async(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = data_store_key_arg(&values, 1, "UpdateAsync")?;
    let callback = function_arg(&values, 2, "UpdateAsync")?;
    let slot = data_store_state(lua, this)?;
    let store: LuaTable = slot.get("values")?;

    let old: LuaValue = store.get(key.as_str())?;
    let old_arg = match old {
        LuaValue::Nil => LuaValue::Nil,
        value => copy_stored_value(lua, value, "DataStore")?,
    };
    let new_value: LuaValue = callback.call((old_arg, LuaValue::Nil))?;

    let stored = if matches!(new_value, LuaValue::Nil) {
        store.set(key.as_str(), LuaValue::Nil)?;
        LuaValue::Nil
    } else {
        if this.is_a(ORDERED_DATA_STORE_CLASS) {
            ordered_store_value_check(&new_value)?;
        }
        let copy = copy_stored_value(lua, new_value, "DataStore")?;
        store.set(key.as_str(), copy.clone())?;
        copy
    };
    let _version = next_data_store_version(&slot)?;
    fire_data_store_update(lua, this, &key, &stored);
    match stored {
        LuaValue::Nil => Ok(LuaValue::Nil),
        value => copy_stored_value(lua, value, "DataStore"),
    }
}

fn data_store_remove_async(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = data_store_key_arg(&values, 1, "RemoveAsync")?;
    let slot = data_store_state(lua, this)?;
    let store: LuaTable = slot.get("values")?;
    let old: LuaValue = store.get(key.as_str())?;
    store.set(key.as_str(), LuaValue::Nil)?;
    let _version = next_data_store_version(&slot)?;
    fire_data_store_update(lua, this, &key, &LuaValue::Nil);
    match old {
        LuaValue::Nil => Ok(LuaValue::Nil),
        value => copy_stored_value(lua, value, "DataStore"),
    }
}

fn data_store_increment_async(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = data_store_key_arg(&values, 1, "IncrementAsync")?;
    let delta = optional_number_arg(&values, 2, "IncrementAsync")?.unwrap_or(1.0);
    let slot = data_store_state(lua, this)?;
    let store: LuaTable = slot.get("values")?;
    let old: LuaValue = store.get(key.as_str())?;
    let old_number = match old {
        LuaValue::Nil => 0.0,
        LuaValue::Integer(integer) => integer as f64,
        LuaValue::Number(number) => number,
        _ => {
            return Err(LuaError::RuntimeError(
                "Cannot increment a value that is not a number".to_string(),
            ));
        }
    };
    let new_number = old_number + delta;
    store.set(key.as_str(), new_number)?;
    let result = LuaValue::Number(new_number);
    fire_data_store_update(lua, this, &key, &result);
    Ok(result)
}

fn connect_signal(signal: LuaValue, callback: LuaFunction) -> LuaResult<LuaValue> {
    match signal {
        LuaValue::UserData(userdata) => userdata.call_method::<LuaValue>("Connect", callback),
        _ => Err(LuaError::RuntimeError(
            "Failed to connect to signal".to_string(),
        )),
    }
}

fn data_store_on_update(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = data_store_key_arg(&values, 1, "OnUpdate")?;
    let callback = function_arg(&values, 2, "OnUpdate")?;
    let signal = signals::get_signal(lua, *this, &format!("ds_update:{key}"), "OnUpdate")?;
    connect_signal(signal, callback)
}

fn data_store_batch_get_async(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let keys = table_arg(&values, 1, "BatchGetAsync")?;
    let store = data_store_values(lua, this)?;
    let out = lua.create_table()?;
    for pair in keys.sequence_values::<LuaValue>() {
        let key = pair?;
        let key = match key {
            LuaValue::String(text) => text.to_string_lossy(),
            other => return Err(argument_error(1, "BatchGetAsync", "string", &other)),
        };
        let stored: LuaValue = store.get(key.as_str())?;
        if !matches!(stored, LuaValue::Nil) {
            let entry = lua.create_table()?;
            entry.set("value", copy_stored_value(lua, stored, "DataStore")?)?;
            out.set(key, entry)?;
        }
    }
    Ok(LuaValue::Table(out))
}

fn ordered_data_store_get_sorted(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let ascending = bool_arg(&values, 1, "GetSortedAsync")?;
    let page_size = optional_number_arg(&values, 2, "GetSortedAsync")?
        .unwrap_or(50.0)
        .max(1.0) as usize;
    let min_value = optional_number_arg(&values, 3, "GetSortedAsync")?;
    let max_value = optional_number_arg(&values, 4, "GetSortedAsync")?;

    let store = data_store_values(lua, this)?;
    let mut entries: Vec<(String, f64, LuaValue)> = Vec::new();
    for pair in store.pairs::<LuaValue, LuaValue>() {
        let (key, value) = pair?;
        let key = match key {
            LuaValue::String(text) => text.to_string_lossy(),
            other => other.to_string()?,
        };
        let number = match &value {
            LuaValue::Number(number) => *number,
            LuaValue::Integer(integer) => *integer as f64,
            _ => continue,
        };
        if min_value.is_some_and(|min| number < min) {
            continue;
        }
        if max_value.is_some_and(|max| number > max) {
            continue;
        }
        entries.push((key, number, value));
    }
    entries.sort_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    if !ascending {
        entries.reverse();
    }

    let pages = lua.create_table()?;
    let mut page = lua.create_table()?;
    let mut in_page = 0usize;
    let mut page_count = 0usize;
    for (key, _, value) in entries {
        in_page += 1;
        let entry = lua.create_table()?;
        entry.set("key", key)?;
        entry.set("value", copy_stored_value(lua, value, "DataStore")?)?;
        page.set(in_page, entry)?;
        if in_page == page_size {
            page_count += 1;
            pages.set(page_count, page);
            page = lua.create_table()?;
            in_page = 0;
        }
    }
    if in_page > 0 {
        page_count += 1;
        pages.set(page_count, page);
    }
    if page_count == 0 {
        pages.set(1, lua.create_table()?);
    }

    let pages_instance = Instance::new_in_dom(this.dom_id, "DataStorePages");
    pages_instance.set_parent(Some(*this));
    let slot = state_slot(
        lua,
        &format!("pages:{}", instance_state_key(&pages_instance)),
    )?;
    slot.set("pages", pages)?;
    slot.set("index", 1.0)?;
    instance_to_lua(lua, pages_instance)
}

fn pages_state(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    state_slot(lua, &format!("pages:{}", instance_state_key(this)))
}

fn pages_get_current_page(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    let slot = pages_state(lua, this)?;
    let pages: LuaTable = slot.get("pages")?;
    let index = slot.get::<f64>("index").unwrap_or(1.0) as usize;
    pages.get(index)
}

fn pages_advance(_lua: &Lua, this: &Instance, (): ()) -> LuaResult<()> {
    let slot = pages_state(_lua, this)?;
    let pages: LuaTable = slot.get("pages")?;
    let index = slot.get::<f64>("index").unwrap_or(1.0) as usize;
    if index < pages.raw_len() {
        slot.set("index", (index + 1) as f64)?;
    }
    Ok(())
}

fn pages_is_finished(lua: &Lua, this: &Instance) -> LuaResult<bool> {
    let slot = pages_state(lua, this)?;
    let pages: LuaTable = slot.get("pages")?;
    let index = slot.get::<f64>("index").unwrap_or(1.0) as usize;
    Ok(index >= pages.raw_len())
}

/* ================================================================== */
/* MemoryStoreService                                                 */
/* ================================================================== */

const MEMORY_STORE_SERVICE_CLASS: &str = "MemoryStoreService";
const MEMORY_STORE_HASH_MAP_CLASS: &str = "MemoryStoreHashMap";
const MEMORY_STORE_QUEUE_CLASS: &str = "MemoryStoreQueue";
const MEMORY_STORE_SORTED_MAP_CLASS: &str = "MemoryStoreSortedMap";

fn add_memory_store_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        MEMORY_STORE_SERVICE_CLASS,
        "GetHashMap",
        memory_store_service_get_hash_map,
    );
    add_class_restricted_method(
        m,
        MEMORY_STORE_SERVICE_CLASS,
        "GetQueue",
        memory_store_service_get_queue,
    );
    add_class_restricted_method(
        m,
        MEMORY_STORE_SERVICE_CLASS,
        "GetSortedMap",
        memory_store_service_get_sorted_map,
    );
}

fn memory_store_name_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    let name = string_arg(values, index, member)?;
    if name.is_empty() {
        return Err(LuaError::RuntimeError(
            "Memory store name cannot be empty".to_string(),
        ));
    }
    Ok(name)
}

fn memory_store_key_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    let key = string_arg(values, index, member)?;
    if key.is_empty() {
        return Err(LuaError::RuntimeError("Key cannot be empty".to_string()));
    }
    Ok(key)
}

fn memory_store_service_get_hash_map(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let name = memory_store_name_arg(&values, 1, "GetHashMap")?;
    let map = find_or_create_child_by_tags(
        this,
        MEMORY_STORE_HASH_MAP_CLASS,
        &[("MemoryStoreName", name.as_str())],
    );
    instance_to_lua(lua, map)
}

fn memory_store_service_get_queue(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let name = memory_store_name_arg(&values, 1, "GetQueue")?;
    let _timeout = optional_number_arg(&values, 2, "GetQueue")?;
    let queue = find_or_create_child_by_tags(
        this,
        MEMORY_STORE_QUEUE_CLASS,
        &[("MemoryStoreName", name.as_str())],
    );
    instance_to_lua(lua, queue)
}

fn memory_store_service_get_sorted_map(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let name = memory_store_name_arg(&values, 1, "GetSortedMap")?;
    let map = find_or_create_child_by_tags(
        this,
        MEMORY_STORE_SORTED_MAP_CLASS,
        &[("MemoryStoreName", name.as_str())],
    );
    instance_to_lua(lua, map)
}

fn memory_store_state(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    let name = attribute_string(this, "MemoryStoreName").unwrap_or_default();
    let slot = state_slot(
        lua,
        &format!(
            "memorystore:{}:{}:{}",
            this.dom_id,
            this.get_class_name(),
            name
        ),
    )?;
    if !matches!(slot.get::<LuaValue>("items"), Ok(LuaValue::Table(_))) {
        slot.set("items", lua.create_table()?)?;
    }
    Ok(slot)
}

fn memory_store_items(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    let slot = memory_store_state(lua, this)?;
    slot.get("items")
}

fn add_memory_store_hash_map_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        MEMORY_STORE_HASH_MAP_CLASS,
        "ListItemsAsync",
        memory_store_hash_map_list_items,
    );
}

fn memory_store_hash_map_get(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "GetAsync")?;
    let items = memory_store_items(lua, this)?;
    match items.get::<LuaValue>(key.as_str())? {
        LuaValue::Nil => Ok(LuaValue::Nil),
        value => copy_stored_value(lua, value, "MemoryStore"),
    }
}

fn memory_store_hash_map_set(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<bool> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "SetAsync")?;
    let value = arg_at(&values, 2);
    if matches!(value, LuaValue::Nil) {
        return Err(LuaError::RuntimeError(
            "Cannot store nil in MemoryStore".to_string(),
        ));
    }
    let _expiration = number_arg(&values, 3, "SetAsync")?;
    let copy = copy_stored_value(lua, value, "MemoryStore")?;
    let items = memory_store_items(lua, this)?;
    let existed = items.contains_key(key.as_str())?;
    items.set(key.as_str(), copy)?;
    Ok(existed)
}

fn memory_store_hash_map_remove(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "RemoveAsync")?;
    let items = memory_store_items(lua, this)?;
    items.set(key.as_str(), LuaValue::Nil)?;
    Ok(())
}

fn memory_store_hash_map_update(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "UpdateAsync")?;
    let callback = function_arg(&values, 2, "UpdateAsync")?;
    let _expiration = number_arg(&values, 3, "UpdateAsync")?;
    let items = memory_store_items(lua, this)?;
    let old: LuaValue = items.get(key.as_str())?;
    let old_arg = match old {
        LuaValue::Nil => LuaValue::Nil,
        value => copy_stored_value(lua, value, "MemoryStore")?,
    };
    let new_value: LuaValue = callback.call(old_arg)?;
    if matches!(new_value, LuaValue::Nil) {
        items.set(key.as_str(), LuaValue::Nil)?;
        return Ok(LuaValue::Nil);
    }
    let copy = copy_stored_value(lua, new_value, "MemoryStore")?;
    items.set(key.as_str(), copy.clone())?;
    Ok(copy)
}

fn memory_store_hash_map_list_items(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let count = number_arg(&values, 1, "ListItemsAsync")?.max(0.0) as usize;
    let items = memory_store_items(lua, this)?;
    let page = lua.create_table()?;
    let mut index = 0usize;
    for pair in items.pairs::<LuaValue, LuaValue>() {
        if index >= count {
            break;
        }
        let (key, value) = pair?;
        index += 1;
        let entry = lua.create_table()?;
        entry.set("key", key)?;
        entry.set("value", copy_stored_value(lua, value, "MemoryStore")?)?;
        page.set(index, entry)?;
    }
    let pages = lua.create_table()?;
    pages.set(1, page)?;
    let class = if class_exists("MemoryStoreHashMapPages") {
        "MemoryStoreHashMapPages"
    } else {
        "DataStorePages"
    };
    let pages_instance = Instance::new_in_dom(this.dom_id, class);
    pages_instance.set_parent(Some(*this));
    let slot = state_slot(
        lua,
        &format!("pages:{}", instance_state_key(&pages_instance)),
    )?;
    slot.set("pages", pages)?;
    slot.set("index", 1.0)?;
    instance_to_lua(lua, pages_instance)
}

fn add_memory_store_queue_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        MEMORY_STORE_QUEUE_CLASS,
        "AddAsync",
        memory_store_queue_add,
    );
    add_class_restricted_method(
        m,
        MEMORY_STORE_QUEUE_CLASS,
        "ReadAsync",
        memory_store_queue_read,
    );
}

fn memory_store_queue_state(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    let slot = memory_store_state(lua, this)?;
    if !matches!(slot.get::<LuaValue>("queue"), Ok(LuaValue::Table(_))) {
        slot.set("queue", lua.create_table()?)?;
        slot.set("next_seq", 1.0)?;
        slot.set("read", lua.create_table()?)?;
        slot.set("next_read", 1.0)?;
    }
    Ok(slot)
}

fn memory_store_queue_add(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let value = arg_at(&values, 1);
    if matches!(value, LuaValue::Nil) {
        return Err(LuaError::RuntimeError(
            "Cannot store nil in MemoryStore".to_string(),
        ));
    }
    let _expiration = number_arg(&values, 2, "AddAsync")?;
    let priority = optional_number_arg(&values, 3, "AddAsync")?.unwrap_or(0.0);
    let copy = copy_stored_value(lua, value, "MemoryStore")?;
    let slot = memory_store_queue_state(lua, this)?;
    let queue: LuaTable = slot.get("queue")?;
    let seq = slot.get::<f64>("next_seq").unwrap_or(1.0);
    slot.set("next_seq", seq + 1.0)?;
    let entry = lua.create_table()?;
    entry.set("value", copy)?;
    entry.set("priority", priority)?;
    entry.set("seq", seq)?;
    queue.set(queue.raw_len() + 1, entry)?;
    Ok(())
}

fn memory_store_queue_read(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<(LuaValue, String)> {
    let values = args.into_vec();
    let count = number_arg(&values, 1, "ReadAsync")?;
    if !(1.0..=100.0).contains(&count) {
        return Err(LuaError::RuntimeError(
            "invalid argument #1 to 'ReadAsync' (count must be between 1 and 100)".to_string(),
        ));
    }
    let count = count as usize;
    let all_or_nothing = optional_bool_arg(&values, 2, "ReadAsync")?.unwrap_or(false);
    let _wait_timeout = optional_number_arg(&values, 3, "ReadAsync")?;

    let slot = memory_store_queue_state(lua, this)?;
    let queue: LuaTable = slot.get("queue")?;
    let length = queue.raw_len();

    // Entries become invisible on read: they leave the queue and wait in
    // the read set until RemoveAsync confirms them.
    if all_or_nothing && length < count {
        return Ok((lua.create_table()?.into_lua(lua)?, String::new()));
    }

    let mut candidates: Vec<(usize, f64, f64)> = Vec::with_capacity(length);
    for index in 1..=length {
        let entry: LuaTable = queue.get(index)?;
        candidates.push((
            index,
            entry.get::<f64>("priority").unwrap_or(0.0),
            entry.get::<f64>("seq").unwrap_or(0.0),
        ));
    }
    candidates.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
    });
    let take = candidates.len().min(count);

    let taken: Vec<usize> = candidates.iter().take(take).map(|entry| entry.0).collect();
    let result = lua.create_table()?;
    for (position, index) in taken.iter().enumerate() {
        let entry: LuaTable = queue.get(*index)?;
        result.set(position + 1, entry.get::<LuaValue>("value")?)?;
    }

    let remaining = lua.create_table()?;
    let mut kept = 0usize;
    for index in 1..=length {
        if taken.contains(&index) {
            continue;
        }
        kept += 1;
        let entry: LuaTable = queue.get(index)?;
        remaining.set(kept, entry)?;
    }
    slot.set("queue", remaining)?;

    let read_id_number = slot.get::<f64>("next_read").unwrap_or(1.0) as u64;
    slot.set("next_read", (read_id_number + 1) as f64)?;
    let read_id = format!("read:{read_id_number}");
    let read: LuaTable = slot.get("read")?;
    read.set(read_id.as_str(), take as f64)?;

    Ok((LuaValue::Table(result), read_id))
}

fn memory_store_queue_remove(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let id = string_arg(&values, 1, "RemoveAsync")?;
    let slot = memory_store_queue_state(lua, this)?;
    let read: LuaTable = slot.get("read")?;
    read.set(id, LuaValue::Nil)?;
    Ok(())
}

fn memory_store_queue_size(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<f64> {
    let values = args.into_vec();
    let exclude_invisible = optional_bool_arg(&values, 1, "GetSizeAsync")?.unwrap_or(false);
    let slot = memory_store_queue_state(lua, this)?;
    let queue: LuaTable = slot.get("queue")?;
    let mut size = queue.raw_len() as f64;
    if !exclude_invisible {
        let read: LuaTable = slot.get("read")?;
        for pair in read.pairs::<LuaValue, f64>() {
            let (_, count) = pair?;
            size += count;
        }
    }
    Ok(size)
}

fn add_memory_store_sorted_map_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        MEMORY_STORE_SORTED_MAP_CLASS,
        "GetRangeAsync",
        memory_store_sorted_map_get_range,
    );
}

/*
    GetAsync / SetAsync / UpdateAsync / RemoveAsync / GetSizeAsync exist on
    several service-created classes at once (GlobalDataStore, the three
    MemoryStore primitives). Userdata methods are stored by name, so each of
    these is registered exactly once and dispatches on the receiver's class.
*/
fn add_shared_store_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    // GetAsync is async because HttpService's GetAsync may run Lua code that
    // yields (a custom method doing a network request, or @sol/net itself);
    // a synchronous Rust callback can not resume a yield.
    m.add_async_method("GetAsync", |lua, this, args: LuaMultiValue| async move {
        shared_store_get_async(&lua, &this, args).await
    });
    m.add_method("SetAsync", shared_store_set_async);
    m.add_method("UpdateAsync", shared_store_update_async);
    m.add_method("RemoveAsync", shared_store_remove_async);
    m.add_method("GetSizeAsync", shared_store_get_size_async);
}

fn single_value(value: LuaValue) -> LuaMultiValue {
    LuaMultiValue::from_vec(vec![value])
}

fn invalid_member(this: &Instance, member: &str) -> LuaError {
    LuaError::RuntimeError(format!(
        "{member} is not a valid member of {}",
        instance_error_display(this)
    ))
}

async fn shared_store_get_async(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaMultiValue> {
    if this.is_a(GLOBAL_DATA_STORE_CLASS) {
        Ok(single_value(data_store_get_async(lua, this, args)?))
    } else if this.is_a(HTTP_SERVICE_CLASS) {
        Ok(single_value(http_get_async(lua, this, args).await?))
    } else if this.is_a(MEMORY_STORE_HASH_MAP_CLASS) {
        Ok(single_value(memory_store_hash_map_get(lua, this, args)?))
    } else if this.is_a(MEMORY_STORE_SORTED_MAP_CLASS) {
        let (value, sort_key) = memory_store_sorted_map_get(lua, this, args)?;
        Ok(LuaMultiValue::from_vec(vec![value, sort_key]))
    } else {
        Err(invalid_member(this, "GetAsync"))
    }
}

fn shared_store_set_async(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaMultiValue> {
    if this.is_a(GLOBAL_DATA_STORE_CLASS) {
        Ok(single_value(data_store_set_async(lua, this, args)?))
    } else if this.is_a(MEMORY_STORE_HASH_MAP_CLASS) {
        Ok(single_value(
            memory_store_hash_map_set(lua, this, args)?.into_lua(lua)?,
        ))
    } else if this.is_a(MEMORY_STORE_SORTED_MAP_CLASS) {
        Ok(single_value(
            memory_store_sorted_map_set(lua, this, args)?.into_lua(lua)?,
        ))
    } else {
        Err(invalid_member(this, "SetAsync"))
    }
}

fn shared_store_update_async(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaMultiValue> {
    if this.is_a(GLOBAL_DATA_STORE_CLASS) {
        Ok(single_value(data_store_update_async(lua, this, args)?))
    } else if this.is_a(MEMORY_STORE_HASH_MAP_CLASS) {
        Ok(single_value(memory_store_hash_map_update(lua, this, args)?))
    } else if this.is_a(MEMORY_STORE_SORTED_MAP_CLASS) {
        let (value, sort_key) = memory_store_sorted_map_update(lua, this, args)?;
        Ok(LuaMultiValue::from_vec(vec![value, sort_key]))
    } else {
        Err(invalid_member(this, "UpdateAsync"))
    }
}

fn shared_store_remove_async(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaMultiValue> {
    if this.is_a(GLOBAL_DATA_STORE_CLASS) {
        Ok(single_value(data_store_remove_async(lua, this, args)?))
    } else if this.is_a(MEMORY_STORE_HASH_MAP_CLASS) {
        memory_store_hash_map_remove(lua, this, args)?;
        Ok(LuaMultiValue::new())
    } else if this.is_a(MEMORY_STORE_QUEUE_CLASS) {
        memory_store_queue_remove(lua, this, args)?;
        Ok(LuaMultiValue::new())
    } else if this.is_a(MEMORY_STORE_SORTED_MAP_CLASS) {
        memory_store_sorted_map_remove(lua, this, args)?;
        Ok(LuaMultiValue::new())
    } else {
        Err(invalid_member(this, "RemoveAsync"))
    }
}

fn shared_store_get_size_async(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaMultiValue> {
    if this.is_a(MEMORY_STORE_QUEUE_CLASS) {
        Ok(single_value(
            memory_store_queue_size(lua, this, args)?.into_lua(lua)?,
        ))
    } else if this.is_a(MEMORY_STORE_SORTED_MAP_CLASS) {
        Ok(single_value(
            memory_store_sorted_map_size(lua, this, args)?.into_lua(lua)?,
        ))
    } else {
        Err(invalid_member(this, "GetSizeAsync"))
    }
}

fn sort_key_rank(value: &LuaValue) -> u8 {
    match value {
        LuaValue::Number(_) | LuaValue::Integer(_) => 0,
        LuaValue::String(_) => 1,
        _ => 2,
    }
}

fn sort_key_less(a_sort: &LuaValue, a_key: &str, b_sort: &LuaValue, b_key: &str) -> bool {
    let a_rank = sort_key_rank(a_sort);
    let b_rank = sort_key_rank(b_sort);
    if a_rank != b_rank {
        return a_rank < b_rank;
    }
    match (a_sort, b_sort) {
        (LuaValue::Number(a), LuaValue::Number(b)) => a.total_cmp(b).is_lt(),
        (LuaValue::Integer(a), LuaValue::Integer(b)) => a < b,
        (LuaValue::Number(a), LuaValue::Integer(b)) => a.total_cmp(&(*b as f64)).is_lt(),
        (LuaValue::Integer(a), LuaValue::Number(b)) => (*a as f64).total_cmp(b).is_lt(),
        (LuaValue::String(a), LuaValue::String(b)) => a.to_string_lossy() < b.to_string_lossy(),
        _ => a_key < b_key,
    }
}

fn memory_store_sorted_map_get(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<(LuaValue, LuaValue)> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "GetAsync")?;
    let items = memory_store_items(lua, this)?;
    match items.get::<LuaValue>(key.as_str())? {
        LuaValue::Nil => Ok((LuaValue::Nil, LuaValue::Nil)),
        record => {
            let record: LuaTable = match record {
                LuaValue::Table(table) => table,
                _ => return Ok((LuaValue::Nil, LuaValue::Nil)),
            };
            let value = record.get::<LuaValue>("value")?;
            let value = copy_stored_value(lua, value, "MemoryStore")?;
            Ok((value, record.get::<LuaValue>("sortKey")?))
        }
    }
}

fn memory_store_sorted_map_set(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<bool> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "SetAsync")?;
    let value = arg_at(&values, 2);
    if matches!(value, LuaValue::Nil) {
        return Err(LuaError::RuntimeError(
            "Cannot store nil in MemoryStore".to_string(),
        ));
    }
    let _expiration = number_arg(&values, 3, "SetAsync")?;
    let sort_key = arg_at(&values, 4);
    match &sort_key {
        LuaValue::Nil | LuaValue::String(_) | LuaValue::Number(_) | LuaValue::Integer(_) => {}
        other => return Err(argument_error(4, "SetAsync", "number or string", other)),
    }
    let copy = copy_stored_value(lua, value, "MemoryStore")?;
    let items = memory_store_items(lua, this)?;
    let existed = items.contains_key(key.as_str())?;
    let record = lua.create_table()?;
    record.set("value", copy)?;
    record.set("sortKey", sort_key)?;
    items.set(key.as_str(), record)?;
    Ok(existed)
}

fn memory_store_sorted_map_remove(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<()> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "RemoveAsync")?;
    let items = memory_store_items(lua, this)?;
    items.set(key.as_str(), LuaValue::Nil)?;
    Ok(())
}

fn memory_store_sorted_map_update(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<(LuaValue, LuaValue)> {
    let values = args.into_vec();
    let key = memory_store_key_arg(&values, 1, "UpdateAsync")?;
    let callback = function_arg(&values, 2, "UpdateAsync")?;
    let _expiration = number_arg(&values, 3, "UpdateAsync")?;
    let items = memory_store_items(lua, this)?;

    let (old_value, old_sort) = match items.get::<LuaValue>(key.as_str())? {
        LuaValue::Table(record) => (
            record.get::<LuaValue>("value")?,
            record.get::<LuaValue>("sortKey")?,
        ),
        _ => (LuaValue::Nil, LuaValue::Nil),
    };
    let old_value = match old_value {
        LuaValue::Nil => LuaValue::Nil,
        value => copy_stored_value(lua, value, "MemoryStore")?,
    };
    let (new_value, new_sort): (LuaValue, Option<LuaValue>) =
        callback.call((old_value, old_sort))?;

    if matches!(new_value, LuaValue::Nil) {
        items.set(key.as_str(), LuaValue::Nil)?;
        return Ok((LuaValue::Nil, LuaValue::Nil));
    }
    let sort_value = new_sort.unwrap_or(LuaValue::Nil);
    match &sort_value {
        LuaValue::Nil | LuaValue::String(_) | LuaValue::Number(_) | LuaValue::Integer(_) => {}
        other => return Err(argument_error(1, "UpdateAsync", "number or string", other)),
    }
    let copy = copy_stored_value(lua, new_value, "MemoryStore")?;
    let record = lua.create_table()?;
    record.set("value", copy.clone())?;
    record.set("sortKey", sort_value.clone())?;
    items.set(key.as_str(), record)?;
    Ok((copy, sort_value))
}

fn memory_store_sorted_map_size(
    lua: &Lua,
    this: &Instance,
    _args: LuaMultiValue,
) -> LuaResult<f64> {
    let items = memory_store_items(lua, this)?;
    let mut count = 0usize;
    for pair in items.pairs::<LuaValue, LuaValue>() {
        let _ = pair?;
        count += 1;
    }
    Ok(count as f64)
}

fn memory_store_sorted_map_get_range(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let direction = enum_arg(&values, 1, "GetRangeAsync", "SortDirection")?;
    let count = number_arg(&values, 2, "GetRangeAsync")?;
    if !(1.0..=200.0).contains(&count) {
        return Err(LuaError::RuntimeError(
            "invalid argument #2 to 'GetRangeAsync' (count must be between 1 and 200)".to_string(),
        ));
    }
    let count = count as usize;
    let lower = match arg_at(&values, 3) {
        LuaValue::Table(table) => Some(table),
        LuaValue::Nil => None,
        other => return Err(argument_error(3, "GetRangeAsync", "table", &other)),
    };
    let upper = match arg_at(&values, 4) {
        LuaValue::Table(table) => Some(table),
        LuaValue::Nil => None,
        other => return Err(argument_error(4, "GetRangeAsync", "table", &other)),
    };

    let items = memory_store_items(lua, this)?;
    let mut entries: Vec<(String, LuaValue, LuaValue)> = Vec::new();
    for pair in items.pairs::<LuaValue, LuaValue>() {
        let (key, record) = pair?;
        let key = match key {
            LuaValue::String(text) => text.to_string_lossy(),
            other => other.to_string()?,
        };
        if let LuaValue::Table(record) = record {
            entries.push((
                key,
                record.get::<LuaValue>("value")?,
                record.get::<LuaValue>("sortKey")?,
            ));
        }
    }
    entries.sort_by(|a, b| {
        if sort_key_less(&a.2, &a.0, &b.2, &b.0) {
            std::cmp::Ordering::Less
        } else if sort_key_less(&b.2, &b.0, &a.2, &a.0) {
            std::cmp::Ordering::Greater
        } else {
            a.0.cmp(&b.0)
        }
    });
    if direction.name == "Descending" {
        entries.reverse();
    }

    let out = lua.create_table()?;
    let mut index = 0usize;
    for (key, value, sort_key) in entries {
        if index >= count {
            break;
        }
        if let Some(bound) = &lower
            && !memory_store_above_bound(&sort_key, &key, bound)?
        {
            continue;
        }
        if let Some(bound) = &upper
            && !memory_store_below_bound(&sort_key, &key, bound)?
        {
            continue;
        }
        index += 1;
        let entry = lua.create_table()?;
        entry.set("key", key)?;
        entry.set("value", copy_stored_value(lua, value, "MemoryStore")?)?;
        entry.set("sortKey", sort_key)?;
        out.set(index, entry)?;
    }
    Ok(LuaValue::Table(out))
}

fn memory_store_above_bound(sort_key: &LuaValue, key: &str, bound: &LuaTable) -> LuaResult<bool> {
    match bound.get::<LuaValue>("sortKey")? {
        LuaValue::Nil => match bound.get::<LuaValue>("key")? {
            LuaValue::Nil => Ok(true),
            LuaValue::String(bound_key) => {
                let bound_key = bound_key.to_string_lossy().to_string();
                Ok(key > bound_key.as_str())
            }
            _ => Ok(true),
        },
        bound_sort => Ok(sort_key_less(&bound_sort, "", sort_key, key)),
    }
}

fn memory_store_below_bound(sort_key: &LuaValue, key: &str, bound: &LuaTable) -> LuaResult<bool> {
    match bound.get::<LuaValue>("sortKey")? {
        LuaValue::Nil => match bound.get::<LuaValue>("key")? {
            LuaValue::Nil => Ok(true),
            LuaValue::String(bound_key) => {
                let bound_key = bound_key.to_string_lossy().to_string();
                Ok(key < bound_key.as_str())
            }
            _ => Ok(true),
        },
        bound_sort => Ok(sort_key_less(sort_key, key, &bound_sort, "")),
    }
}

/* ================================================================== */
/* MessagingService                                                   */
/* ================================================================== */

const MESSAGING_SERVICE_CLASS: &str = "MessagingService";

fn add_messaging_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        MESSAGING_SERVICE_CLASS,
        "PublishAsync",
        messaging_publish,
    );
    add_class_restricted_method(
        m,
        MESSAGING_SERVICE_CLASS,
        "SubscribeAsync",
        messaging_subscribe,
    );
}

fn messaging_topic_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<String> {
    let topic = string_arg(values, index, member)?;
    if topic.is_empty() || topic.len() > 80 {
        return Err(LuaError::RuntimeError(
            "Topic name must be between 1 and 80 characters".to_string(),
        ));
    }
    Ok(topic)
}

fn unix_time_millis() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0)
}

/*
    Topics are local to the process: PublishAsync delivers synchronously to
    every subscription on the same topic via the ordinary signal registry,
    with the engine's { Data, Sent } envelope.
*/
fn messaging_publish(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let topic = messaging_topic_arg(&values, 1, "PublishAsync")?;
    let message = arg_at(&values, 2);
    if matches!(message, LuaValue::Nil) {
        return Err(LuaError::RuntimeError(
            "Cannot publish nil message".to_string(),
        ));
    }
    let data = copy_stored_value(lua, message, "MessagingService")?;
    let envelope = lua.create_table()?;
    envelope.set("Data", data)?;
    envelope.set("Sent", unix_time_millis())?;
    signals::fire(
        lua,
        *this,
        &format!("messaging:{topic}"),
        &[LuaValue::Table(envelope)],
    );
    Ok(())
}

fn messaging_subscribe(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let topic = messaging_topic_arg(&values, 1, "SubscribeAsync")?;
    let callback = function_arg(&values, 2, "SubscribeAsync")?;
    let signal = signals::get_signal(lua, *this, &format!("messaging:{topic}"), "MessageReceived")?;
    connect_signal(signal, callback)
}

/* ================================================================== */
/* TeleportService                                                    */
/* ================================================================== */

const TELEPORT_SERVICE_CLASS: &str = "TeleportService";

fn add_teleport_service_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        TELEPORT_SERVICE_CLASS,
        "GetTeleportSetting",
        teleport_get_setting,
    );
    add_class_restricted_method(
        m,
        TELEPORT_SERVICE_CLASS,
        "SetTeleportSetting",
        teleport_set_setting,
    );
    add_class_restricted_method(m, TELEPORT_SERVICE_CLASS, "Teleport", teleport_legacy);
    add_class_restricted_method(m, TELEPORT_SERVICE_CLASS, "TeleportAsync", teleport_async);
    add_class_restricted_method(
        m,
        TELEPORT_SERVICE_CLASS,
        "ReserveServer",
        teleport_reserve_server,
    );
    add_class_restricted_method(
        m,
        TELEPORT_SERVICE_CLASS,
        "ReserveServerAsync",
        teleport_reserve_server,
    );
    add_class_restricted_method(
        m,
        TELEPORT_SERVICE_CLASS,
        "GetLocalPlayerTeleportData",
        |_, _, ()| Ok(LuaValue::Nil),
    );
    add_class_restricted_method(
        m,
        TELEPORT_SERVICE_CLASS,
        "GetArrivingTeleportGui",
        |_, _, ()| Ok(LuaValue::Nil),
    );
}

fn teleport_settings(lua: &Lua, this: &Instance) -> LuaResult<LuaTable> {
    state_slot(lua, &format!("teleport_settings:{}", dom_state_key(this)))
}

fn add_teleport_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    for (member, kind) in [
        ("TeleportInitFailed", "event:TeleportInitFailed"),
        (
            "LocalPlayerArrivedFromTeleport",
            "event:LocalPlayerArrivedFromTeleport",
        ),
    ] {
        add_field_with_fallback(f, TELEPORT_SERVICE_CLASS, member, move |lua, this| {
            signals::get_signal(lua, *this, kind, member)
        });
    }
}

fn teleport_get_setting(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let setting = string_arg(&values, 1, "GetTeleportSetting")?;
    let settings = teleport_settings(lua, this)?;
    match settings.get::<LuaValue>(setting.as_str())? {
        LuaValue::Nil => Ok(LuaValue::Nil),
        value => copy_stored_value(lua, value, "TeleportService"),
    }
}

fn teleport_set_setting(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let setting = string_arg(&values, 1, "SetTeleportSetting")?;
    let value = arg_at(&values, 2);
    let stored = match value {
        LuaValue::Nil => LuaValue::Nil,
        value => copy_stored_value(lua, value, "TeleportService")?,
    };
    let settings = teleport_settings(lua, this)?;
    settings.set(setting, stored)
}

/*
    A real teleport hands the player to another server, which cannot happen
    in-process. Valid calls report the engine's failure event instead of
    silently doing nothing, so listeners still run deterministically.
*/
fn teleport_failure(
    lua: &Lua,
    this: &Instance,
    player: Option<Instance>,
    place_id: f64,
) -> LuaResult<()> {
    let result = enum_value(lua, "TeleportResult", "Failure")?;
    let message = lua.create_string("Teleport is not available in this environment")?;
    let player_value = match player {
        Some(player) => instance_to_lua(lua, player)?,
        None => LuaValue::Nil,
    };
    signals::fire(
        lua,
        *this,
        "event:TeleportInitFailed",
        &[
            player_value,
            result,
            LuaValue::String(message),
            LuaValue::Number(place_id),
            LuaValue::Nil,
        ],
    );
    Ok(())
}

fn teleport_player_arg(values: &[LuaValue], index: usize, member: &str) -> LuaResult<Instance> {
    let player = instance_arg(values, index, member)?;
    if !player.is_a("Player") {
        return Err(LuaError::RuntimeError(format!(
            "invalid argument #{index} to '{member}' (Player expected, got Instance)"
        )));
    }
    Ok(player)
}

fn teleport_legacy(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let place_id = number_arg(&values, 1, "Teleport")?;
    let player = match arg_at(&values, 2) {
        LuaValue::Nil => None,
        _ => Some(teleport_player_arg(&values, 2, "Teleport")?),
    };
    teleport_failure(lua, this, player, place_id)
}

fn teleport_async(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let place_id = number_arg(&values, 1, "TeleportAsync")?;
    let players = table_arg(&values, 2, "TeleportAsync")?;
    if !matches!(arg_at(&values, 3), LuaValue::Nil) {
        let options = instance_arg(&values, 3, "TeleportAsync")?;
        if !options.is_a("TeleportOptions") {
            return Err(LuaError::RuntimeError(
                "invalid argument #3 to 'TeleportAsync' (TeleportOptions expected, got Instance)"
                    .to_string(),
            ));
        }
    }
    let mut player_list = Vec::new();
    for pair in players.sequence_values::<LuaValue>() {
        let value = pair?;
        match value {
            LuaValue::UserData(userdata) => {
                let borrowed = userdata.borrow::<Instance>();
                match borrowed {
                    Ok(player) if player.is_a("Player") => player_list.push(*player),
                    Ok(_) => {
                        return Err(LuaError::RuntimeError(
                            "invalid argument #2 to 'TeleportAsync' (Array of Player expected)"
                                .to_string(),
                        ));
                    }
                    Err(_) => {
                        return Err(LuaError::RuntimeError(
                            "invalid argument #2 to 'TeleportAsync' (Array of Player expected)"
                                .to_string(),
                        ));
                    }
                }
            }
            other => {
                return Err(argument_error(2, "TeleportAsync", "Instance", &other));
            }
        }
    }
    if player_list.is_empty() {
        return Err(LuaError::RuntimeError(
            "invalid argument #2 to 'TeleportAsync' (Array of Player expected, got empty array)"
                .to_string(),
        ));
    }
    for player in player_list {
        teleport_failure(lua, this, Some(player), place_id)?;
    }
    Ok(LuaValue::Nil)
}

fn teleport_reserve_server(
    _lua: &Lua,
    _this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<(String, String)> {
    let values = args.into_vec();
    let _place_id = number_arg(&values, 1, "ReserveServer")?;
    Ok((random_guid(), random_guid()))
}

/* ================================================================== */
/* Players / Player                                                   */
/* ================================================================== */

const PLAYERS_CLASS: &str = "Players";
const PLAYER_CLASS: &str = "Player";

fn add_players_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    add_player_default_fields(f);
    // LocalPlayer, PlayerAdded and CharacterAdded are already served by
    // the Player simulation in humanoid.rs.
    for (member, kind) in [
        ("PlayerRemoving", "event:PlayerRemoving"),
        ("PlayerConnecting", "event:PlayerConnecting"),
        ("PlayerDisconnecting", "event:PlayerDisconnecting"),
        ("PlayerRejoining", "event:PlayerRejoining"),
        ("PlayerMembershipChanged", "event:PlayerMembershipChanged"),
    ] {
        add_field_with_fallback(f, PLAYERS_CLASS, member, move |lua, this| {
            signals::get_signal(lua, *this, kind, member)
        });
    }
    for (member, kind) in [
        ("CharacterRemoving", "event:CharacterRemoving"),
        ("Chatted", "event:Chatted"),
    ] {
        add_field_with_fallback(f, PLAYER_CLASS, member, move |lua, this| {
            signals::get_signal(lua, *this, kind, member)
        });
    }
}

fn add_players_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    // GetPlayers and GetPlayerFromCharacter already exist in humanoid.rs;
    // only the deprecated aliases and the missing members are added here.
    for name in ["getPlayers", "players"] {
        add_class_restricted_method(m, PLAYERS_CLASS, name, players_get_players);
    }
    add_class_restricted_method(
        m,
        PLAYERS_CLASS,
        "GetPlayerByUserId",
        players_get_player_by_user_id,
    );
    add_class_restricted_method(m, PLAYER_CLASS, "Kick", player_kick);
    add_class_restricted_method(
        m,
        PLAYER_CLASS,
        "DistanceFromCharacter",
        player_distance_from_character,
    );
}

/*
    Player properties whose defaults the bundled database is missing. The
    values are the engine's creation defaults for a Player instance.
*/
fn add_player_default_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    for (member, default) in [
        ("AccountAge", DefaultValue::Number(0.0)),
        ("AutoJumpEnabled", DefaultValue::Bool(true)),
        ("CameraMaxZoomDistance", DefaultValue::Number(400.0)),
        ("CameraMinZoomDistance", DefaultValue::Number(0.5)),
        ("CanLoadCharacterAppearance", DefaultValue::Bool(true)),
        ("CharacterAppearanceId", DefaultValue::Number(0.0)),
        ("DevEnableMouseLock", DefaultValue::Bool(true)),
        ("DisplayName", DefaultValue::Text("")),
        ("FollowUserId", DefaultValue::Number(0.0)),
        ("HasRobloxSubscription", DefaultValue::Bool(false)),
        ("HasVerifiedBadge", DefaultValue::Bool(false)),
        ("HealthDisplayDistance", DefaultValue::Number(100.0)),
        ("NameDisplayDistance", DefaultValue::Number(100.0)),
        ("Neutral", DefaultValue::Bool(false)),
        ("PartyId", DefaultValue::Text("")),
        ("PlatformName", DefaultValue::Text("")),
        ("StepIdOffset", DefaultValue::Number(0.0)),
        ("Teleported", DefaultValue::Bool(false)),
        ("TeleportedIn", DefaultValue::Bool(false)),
        ("UserId", DefaultValue::Number(0.0)),
        ("userId", DefaultValue::Number(0.0)),
        ("VRDevice", DefaultValue::Text("")),
        ("VREnabled", DefaultValue::Bool(false)),
        (
            "CameraMode",
            DefaultValue::EnumItem("CameraMode", "Classic"),
        ),
        (
            "DevComputerCameraMode",
            DefaultValue::EnumItem("DevComputerCameraMovementMode", "UserChoice"),
        ),
        (
            "DevComputerMovementMode",
            DefaultValue::EnumItem("DevComputerMovementMode", "UserChoice"),
        ),
        (
            "DevTouchCameraMode",
            DefaultValue::EnumItem("DevTouchCameraMovementMode", "UserChoice"),
        ),
        (
            "DevTouchMovementMode",
            DefaultValue::EnumItem("DevTouchMovementMode", "UserChoice"),
        ),
    ] {
        add_default_value_field(f, PLAYER_CLASS, member, default);
    }
}

fn add_service_default_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    add_default_value_field(
        f,
        PATHFINDING_SERVICE_CLASS,
        "EmptyCutoff",
        DefaultValue::Number(0.16),
    );
    add_default_value_field(
        f,
        TELEPORT_SERVICE_CLASS,
        "CustomizedTeleportUI",
        DefaultValue::Bool(false),
    );
}

fn players_get_players(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    let players: Vec<Instance> = this
        .get_children()
        .into_iter()
        .filter(|child| child.is_a(PLAYER_CLASS))
        .collect();
    instances_to_lua(lua, players)
}

fn players_get_player_by_user_id(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let user_id = number_arg(&values, 1, "GetPlayerByUserId")?;
    for child in this.get_children() {
        if !child.is_a(PLAYER_CLASS) {
            continue;
        }
        if let Some(DomValue::Int64(id)) = child.get_property("UserId")
            && id as f64 == user_id
        {
            return instance_to_lua(lua, child);
        }
    }
    Ok(LuaValue::Nil)
}

fn player_kick(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let _message = optional_string_arg(&values, 1, "Kick", "")?;
    if let Some(parent) = this.get_parent() {
        let value = instance_to_lua(lua, *this)?;
        signals::fire(lua, parent, "event:PlayerRemoving", &[value]);
    }
    let mut instance = *this;
    instance.destroy();
    Ok(())
}

fn player_distance_from_character(
    lua: &Lua,
    this: &Instance,
    position: LuaUserDataRef<LuaVector3>,
) -> LuaResult<f32> {
    let character = match this.get_property("Character") {
        Some(DomValue::Ref(referent)) => Instance::new_opt(this.dom_id, referent),
        _ => None,
    };
    let Some(character) = character else {
        return Ok(0.0);
    };
    let pivot = humanoid::generic_property_get(lua, &character, "WorldPivot")?;
    let center = match pivot {
        LuaValue::UserData(userdata) => {
            let cframe = userdata.borrow::<crate::datatypes::types::CFrame>()?;
            cframe.0.w_axis.truncate()
        }
        _ => return Ok(0.0),
    };
    Ok((center - position.0).length())
}

/* ================================================================== */
/* Lighting                                                           */
/* ================================================================== */

const LIGHTING_CLASS: &str = "Lighting";
const LIGHTING_DEFAULT_HOURS: f64 = 14.0;
const LIGHTING_DEFAULT_BRIGHTNESS: f64 = 2.0;
const LIGHTING_DEFAULT_FOG_END: f64 = 100_000.0;

fn add_lighting_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    add_field_with_fallback(f, LIGHTING_CLASS, "ClockTime", lighting_clock_time_get);
    add_class_restricted_setter(f, LIGHTING_CLASS, "ClockTime", lighting_clock_time_set);
    add_field_with_fallback(f, LIGHTING_CLASS, "TimeOfDay", lighting_time_of_day_get);
    add_class_restricted_setter(f, LIGHTING_CLASS, "TimeOfDay", lighting_time_of_day_set);
    add_field_with_fallback(
        f,
        LIGHTING_CLASS,
        "GeographicLatitude",
        lighting_geographic_latitude_get,
    );
    add_class_restricted_setter(
        f,
        LIGHTING_CLASS,
        "GeographicLatitude",
        lighting_geographic_latitude_set,
    );
    add_field_with_fallback(f, LIGHTING_CLASS, "Ambient", lighting_ambient_get);
    add_field_with_fallback(f, LIGHTING_CLASS, "Brightness", lighting_brightness_get);
    add_field_with_fallback(f, LIGHTING_CLASS, "FogEnd", lighting_fog_end_get);
}

fn add_lighting_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    add_class_restricted_method(
        m,
        LIGHTING_CLASS,
        "GetMinutesAfterMidnight",
        lighting_get_minutes_after_midnight,
    );
    add_class_restricted_method(
        m,
        LIGHTING_CLASS,
        "getMinutesAfterMidnight",
        lighting_get_minutes_after_midnight,
    );
    add_class_restricted_method(
        m,
        LIGHTING_CLASS,
        "SetMinutesAfterMidnight",
        lighting_set_minutes_after_midnight,
    );
    add_class_restricted_method(
        m,
        LIGHTING_CLASS,
        "setMinutesAfterMidnight",
        lighting_set_minutes_after_midnight,
    );
}

fn lighting_number_property(this: &Instance, name: &str) -> Option<f64> {
    match this.get_property(name) {
        Some(DomValue::Float32(value)) => Some(f64::from(value)),
        Some(DomValue::Float64(value)) => Some(value),
        Some(DomValue::Int32(value)) => Some(f64::from(value)),
        Some(DomValue::Int64(value)) => Some(value as f64),
        _ => None,
    }
}

fn parse_time_of_day(text: &str) -> Option<f64> {
    let mut parts = text.split(':');
    let hours: f64 = parts.next()?.trim().parse().ok()?;
    let minutes: f64 = parts.next().unwrap_or("0").trim().parse().ok()?;
    let seconds: f64 = parts.next().unwrap_or("0").trim().parse().ok()?;
    if !(0.0..24.0).contains(&hours)
        || !(0.0..60.0).contains(&minutes)
        || !(0.0..60.0).contains(&seconds)
    {
        return None;
    }
    Some(hours + minutes / 60.0 + seconds / 3600.0)
}

fn format_time_of_day(hours: f64) -> String {
    let wrapped = hours.rem_euclid(24.0);
    let total_seconds = ((wrapped * 3600.0).round() as u64) % 86_400;
    format!(
        "{:02}:{:02}:{:02}",
        total_seconds / 3600,
        (total_seconds % 3600) / 60,
        total_seconds % 60
    )
}

fn lighting_hours(this: &Instance) -> f64 {
    if let Some(hours) = lighting_number_property(this, "ClockTime") {
        return hours.rem_euclid(24.0);
    }
    match this.get_property("TimeOfDay") {
        Some(DomValue::String(text)) => parse_time_of_day(&text).unwrap_or(LIGHTING_DEFAULT_HOURS),
        _ => LIGHTING_DEFAULT_HOURS,
    }
}

fn lighting_clock_time_get(_lua: &Lua, this: &Instance) -> LuaResult<f64> {
    Ok(lighting_hours(this))
}

fn lighting_clock_time_set(lua: &Lua, this: &Instance, value: LuaValue) -> LuaResult<()> {
    let hours = match value {
        LuaValue::Number(number) => number,
        LuaValue::Integer(integer) => integer as f64,
        other => return Err(argument_error(1, "ClockTime", "number", &other)),
    };
    let wrapped = hours.rem_euclid(24.0);
    humanoid::generic_property_set(lua, this, "ClockTime", wrapped.into_lua(lua)?)?;
    humanoid::generic_property_set(
        lua,
        this,
        "TimeOfDay",
        format_time_of_day(wrapped).into_lua(lua)?,
    )
}

fn lighting_time_of_day_get(_lua: &Lua, this: &Instance) -> LuaResult<String> {
    if let Some(DomValue::String(text)) = this.get_property("TimeOfDay") {
        return Ok(text);
    }
    Ok(format_time_of_day(lighting_hours(this)))
}

fn lighting_time_of_day_set(lua: &Lua, this: &Instance, value: LuaValue) -> LuaResult<()> {
    let text = match value {
        LuaValue::String(text) => text.to_string_lossy(),
        other => return Err(argument_error(1, "TimeOfDay", "string", &other)),
    };
    let hours = parse_time_of_day(&text).ok_or_else(|| {
        LuaError::RuntimeError("TimeOfDay must be a time string (HH:MM:SS)".to_string())
    })?;
    humanoid::generic_property_set(
        lua,
        this,
        "TimeOfDay",
        format_time_of_day(hours).into_lua(lua)?,
    )?;
    humanoid::generic_property_set(lua, this, "ClockTime", hours.into_lua(lua)?)
}

/// Numeric reflection default for a property the engine does not store on
/// the instance until it is written (Lighting is the main consumer).
fn reflected_number_default(this: &Instance, name: &str) -> Option<f64> {
    match find_property_info(this.class_name, name)?.value_default? {
        DomValue::Float32(value) => Some(f64::from(*value)),
        DomValue::Float64(value) => Some(*value),
        DomValue::Int32(value) => Some(f64::from(*value)),
        DomValue::Int64(value) => Some(*value as f64),
        _ => None,
    }
}

fn lighting_geographic_latitude_get(_lua: &Lua, this: &Instance) -> LuaResult<f64> {
    Ok(lighting_number_property(this, "GeographicLatitude")
        .or_else(|| reflected_number_default(this, "GeographicLatitude"))
        .unwrap_or(0.0))
}

fn lighting_geographic_latitude_set(lua: &Lua, this: &Instance, value: LuaValue) -> LuaResult<()> {
    let latitude = match value {
        LuaValue::Number(number) => number,
        LuaValue::Integer(integer) => integer as f64,
        other => return Err(argument_error(1, "GeographicLatitude", "number", &other)),
    };
    // No range clamp: the creator docs set this to values beyond +-90
    // (199 in the volcano tutorial, 323 in the indoor-lighting one), and the
    // sun position math wraps the angle anyway.
    humanoid::generic_property_set(lua, this, "GeographicLatitude", latitude.into_lua(lua)?)
}

fn lighting_ambient_get(_lua: &Lua, this: &Instance) -> LuaResult<LuaColor3> {
    match this.get_property("Ambient") {
        Some(DomValue::Color3(color)) => Ok(LuaColor3::from(color)),
        // The engine default is black; the bundled database carries the
        // outdoor ambient grey for this property.
        _ => Ok(LuaColor3 {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        }),
    }
}

fn lighting_brightness_get(_lua: &Lua, this: &Instance) -> LuaResult<f64> {
    Ok(lighting_number_property(this, "Brightness")
        .or_else(|| reflected_number_default(this, "Brightness"))
        .unwrap_or(LIGHTING_DEFAULT_BRIGHTNESS))
}

fn lighting_fog_end_get(_lua: &Lua, this: &Instance) -> LuaResult<f64> {
    Ok(lighting_number_property(this, "FogEnd").unwrap_or(LIGHTING_DEFAULT_FOG_END))
}

fn lighting_get_minutes_after_midnight(_lua: &Lua, this: &Instance, (): ()) -> LuaResult<f64> {
    Ok(lighting_hours(this) * 60.0)
}

fn lighting_set_minutes_after_midnight(lua: &Lua, this: &Instance, minutes: f64) -> LuaResult<()> {
    let hours = (minutes / 60.0).rem_euclid(24.0);
    lighting_clock_time_set(lua, this, LuaValue::Number(hours))
}
