/*!
    Humanoid-family behaviour: the parts of `Humanoid`, `HumanoidDescription`
    and the animation path that a static reflection database cannot express.

    The database already supplies the property surface and most defaults.
    This module adds what sits on top of that:

    - clamped and derived numeric properties (Health, MaxHealth, WalkSpeed,
      JumpPower/JumpHeight, the HipHeight default)
    - read-only runtime properties (MoveDirection, State)
    - the state-enabled matrix, ChangeState/GetState, StateChanged
    - Died/HealthChanged, Died fired once per death
    - MoveTo, TakeDamage, EquipTool, PlayEmoteAsync
    - Animator-backed animation tracks shared by Humanoid, Animator and
      AnimationController
    - HumanoidDescription colour defaults, scale clamps, emotes and the
      ApplyDescription/GetAppliedDescription round-trip
    - Player simulation: `Players:CreateLocalPlayer` / `Players.LocalPlayer`,
      the static R6-style character rig built by `Player:LoadCharacter`,
      `CharacterAdded` / `CharacterAppearanceLoaded`, `Player:GetMouse`, and
      the death -> respawn cycle driven by `Players.CharacterAutoLoads` and
      `Players.RespawnTime`
    - Sound playback methods and events (Play/Stop/Pause/Resume with
      Played/Stopped/Paused/Resumed/Ended) and a coherent `PlaybackState`

    The character rig is positioned once at spawn and never simulated by
    physics, and Sound playback has no audio clock (`TimePosition` stays 0,
    `Ended` never fires). Both limits are documented at their sections.

    Signals raised from inside a property setter or method are delivered
    through `task.defer`: the instance userdata is borrowed for the duration
    of the callback, so a handler that touched it synchronously would hit a
    borrow error. Deferred delivery also matches the engine's default
    `SignalBehavior.Deferred`.
*/

use mlua::prelude::*;

use rbx_dom_weak::{
    types::{
        CFrame as DomCFrame, Color3 as DomColor3, Matrix3 as DomMatrix3, Variant as DomValue,
        VariantType as DomType, Vector3 as DomVector3,
    },
    ustr,
};

use crate::{
    datatypes::{
        conversion::{DomValueToLua, LuaToDomValue},
        extension::zero_variant,
        types::{BrickColor as LuaBrickColor, Color3 as LuaColor3, Enum, EnumItem, enum_item_to_lua},
    },
    shared::{
        classes::{
            add_class_restricted_getter, add_class_restricted_method, add_class_restricted_setter,
            snapshot_userdata,
        },
        instance::find_property_info,
        userdata::interning_cache,
    },
};

use super::{
    Instance,
    base::{self, ensure_not_destroyed},
    instance_error_display, instance_to_lua, instances_to_lua, migration, opt_instance_to_lua,
    signals,
};

const HUMANOID_CLASS: &str = "Humanoid";
const DESCRIPTION_CLASS: &str = "HumanoidDescription";
const ANIMATOR_CLASS: &str = "Animator";
const ANIMATION_CONTROLLER_CLASS: &str = "AnimationController";
const ANIMATION_CLASS: &str = "Animation";
const TOOL_CLASS: &str = "Tool";
const PLAYER_CLASS: &str = "Player";
const PLAYERS_CLASS: &str = "Players";
const MOUSE_CLASS: &str = "Mouse";
const SOUND_CLASS: &str = "Sound";
const MODEL_CLASS: &str = "Model";
const WORKSPACE_CLASS: &str = "Workspace";
const SPAWN_LOCATION_CLASS: &str = "SpawnLocation";

const STATE_ENUM: &str = "HumanoidStateType";
const STATE_NONE: &str = "None";
const STATE_DEAD: &str = "Dead";
const PLAYBACK_STATE_ENUM: &str = "PlaybackState";

// Engine defaults. The bundled reflection database has no default for some of
// these (Health, MoveDirection, WalkToPoint, ...).
const DEFAULT_HEALTH: f32 = 100.0;
const DEFAULT_MAX_HEALTH: f32 = 100.0;
const DEFAULT_WALK_SPEED: f32 = 16.0;
/// WalkSpeed is capped by the engine; negative speeds are legal (reversed
/// controls), hence the symmetric bound.
const MAX_WALK_SPEED: f32 = 500.0;
const DEFAULT_JUMP_POWER: f32 = 50.0;
const DEFAULT_JUMP_HEIGHT: f32 = 7.2;
/// A fresh `Humanoid` answers 0 - the rig height offset is only computed once
/// the humanoid is part of a character (Studio-measured).
const DEFAULT_HIP_HEIGHT: f32 = 0.0;
const DEFAULT_GRAVITY: f32 = 196.2;
/// `Players.RespawnTime` when the database has no stored value.
const DEFAULT_RESPAWN_TIME: f32 = 5.0;

/// Default for `HumanoidDescription` colour properties. The bundled database
/// has no default for them; this is the engine's standard grey for unset
/// `Color3` properties (Medium stone grey), pinned rather than looked up.
const DEFAULT_BODY_COLOR: DomColor3 = DomColor3 {
    r: 0.639_216,
    g: 0.635_294,
    b: 0.647_059,
};

/// Per-instance runtime state (state machine, tracks, applied description)
/// lives here instead of in the dom: it is not a serialized property, and
/// storing it in the property set would leak internal fields into saved files.
const RUNTIME_KEY: &str = "__sol_humanoid_runtime";
const TRACK_CACHE_KEY: &str = "__sol_animation_track_cache";

fn runtime(lua: &Lua) -> LuaResult<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(RUNTIME_KEY) {
        return Ok(table);
    }
    let table = lua.create_table()?;
    lua.set_named_registry_value(RUNTIME_KEY, &table)?;
    Ok(table)
}

fn instance_key(inst: &Instance) -> String {
    format!("{}:{}", inst.dom_id, inst.dom_ref)
}

/// Per-instance runtime state table, created on first use.
fn state_of(lua: &Lua, inst: &Instance) -> LuaResult<LuaTable> {
    let runtime = runtime(lua)?;
    let key = instance_key(inst);
    if let Ok(state) = runtime.get::<LuaTable>(key.as_str()) {
        return Ok(state);
    }
    let state = lua.create_table()?;
    runtime.set(key.as_str(), &state)?;
    Ok(state)
}

/// Gets (creating if needed) a sub-table of a runtime state table.
fn sub_table(lua: &Lua, parent: &LuaTable, key: &str) -> LuaResult<LuaTable> {
    if let Ok(table) = parent.get::<LuaTable>(key) {
        return Ok(table);
    }
    let table = lua.create_table()?;
    parent.set(key, &table)?;
    Ok(table)
}

fn copy_table(lua: &Lua, source: &LuaTable) -> LuaResult<LuaTable> {
    let out = lua.create_table()?;
    for pair in source.pairs::<LuaValue, LuaValue>() {
        let (key, value) = pair?;
        out.set(key, value)?;
    }
    Ok(out)
}

/// Schedules a function for the next resumption, falling back to calling it
/// immediately if the `task` library is not available.
fn defer_function(lua: &Lua, function: LuaFunction) -> LuaResult<()> {
    if let Ok(task) = lua.globals().get::<LuaTable>("task")
        && let Ok(defer) = task.get::<LuaFunction>("defer")
    {
        defer.call::<()>(function)?;
    } else {
        function.call::<()>(())?;
    }
    Ok(())
}

fn defer_signal(lua: &Lua, target: Instance, kind: &str, args: &[LuaValue]) -> LuaResult<()> {
    // No handler or waiter can exist for a signal that was never accessed:
    // skip the closure and the scheduler entirely.
    if !signals::has_signal(lua, &target, kind) {
        return Ok(());
    }
    let kind = kind.to_string();
    let args = args.to_vec();
    let scheduled = lua.create_function(move |lua, ()| {
        signals::fire(lua, target, &kind, &args);
        Ok(())
    })?;
    defer_function(lua, scheduled)
}

fn defer_property_changed(lua: &Lua, target: Instance, prop_name: &str) -> LuaResult<()> {
    // Same early-out for the property signal and the generic Changed event.
    if !signals::has_property_signal(lua, &target, prop_name)
        && !signals::has_signal(lua, &target, "event:Changed")
    {
        return Ok(());
    }
    let prop_name = prop_name.to_string();
    let scheduled = lua.create_function(move |lua, ()| {
        signals::fire_property_changed(lua, target, &prop_name);
        Ok(())
    })?;
    defer_function(lua, scheduled)
}

fn read_f32(inst: &Instance, name: &str) -> Option<f32> {
    match inst.get_property(name) {
        Some(DomValue::Float32(value)) => Some(value),
        Some(DomValue::Float64(value)) => Some(value as f32),
        Some(DomValue::Int32(value)) => Some(value as f32),
        Some(DomValue::Int64(value)) => Some(value as f32),
        _ => None,
    }
}

/// Writes a Float32 property and raises its Changed signals, returning
/// whether the value actually changed (same-value writes are a no-op).
/// The compare and the write share one dom borrow.
fn write_f32(lua: &Lua, inst: Instance, name: &str, value: f32) -> LuaResult<bool> {
    let changed = inst.with_dom_mut(|dom| {
        let Some(node) = dom.get_by_ref_mut(inst.dom_ref) else {
            return false;
        };
        let key = ustr(name);
        let current = match node.properties.get(&key) {
            Some(DomValue::Float32(value)) => Some(*value),
            Some(DomValue::Float64(value)) => Some(*value as f32),
            Some(DomValue::Int32(value)) => Some(*value as f32),
            Some(DomValue::Int64(value)) => Some(*value as f32),
            _ => None,
        };
        if current == Some(value) {
            return false;
        }
        node.properties.insert(key, DomValue::Float32(value));
        true
    });
    if changed {
        defer_property_changed(lua, inst, name)?;
    }
    Ok(changed)
}

fn read_bool(inst: &Instance, name: &str) -> Option<bool> {
    match inst.get_property(name) {
        Some(DomValue::Bool(value)) => Some(value),
        _ => None,
    }
}

fn read_ref(inst: &Instance, name: &str) -> Option<Instance> {
    match inst.get_property(name) {
        Some(DomValue::Ref(referent)) => Instance::new_opt(inst.dom_id, referent),
        _ => None,
    }
}

fn offset_position(position: DomVector3, x: f32, y: f32) -> DomVector3 {
    DomVector3::new(position.x + x, position.y + y, position.z)
}

fn part_cframe(position: DomVector3) -> DomValue {
    DomValue::CFrame(DomCFrame::new(position, DomMatrix3::identity()))
}

/// Writes a part's Color and the BrickColor the engine derives from it, so
/// both views of the same appearance stay coherent.
fn set_part_color(part: &Instance, color: DomColor3) {
    part.set_property("Color", DomValue::Color3(color));
    let brick = LuaBrickColor::from(LuaColor3::from(color));
    part.set_property("BrickColor", DomValue::BrickColor(brick.into()));
}

/// Looks up a function of the `task` library, on the globals first and then
/// through `@sol/task` (Sol does not inject the library into plain scripts).
fn task_function(lua: &Lua, name: &str) -> Option<LuaFunction> {
    if let Ok(task) = lua.globals().get::<LuaTable>("task")
        && let Ok(function) = task.get::<LuaFunction>(name)
    {
        return Some(function);
    }
    let require = lua.globals().get::<LuaFunction>("require").ok()?;
    let task: LuaTable = require.call("@sol/task").ok()?;
    task.get::<LuaFunction>(name).ok()
}

/// Finds a class anywhere in the instance's dom by breadth-first search.
/// The predicate runs against the raw dom while its lock is held, so it must
/// not call back into any Instance method.
fn find_in_dom(inst: &Instance, class_name: &str) -> Option<Instance> {
    let found = inst.with_dom(|dom| {
        let mut queue = std::collections::VecDeque::from([dom.root_ref()]);
        while let Some(referent) = queue.pop_front() {
            let Some(item) = dom.get_by_ref(referent) else {
                continue;
            };
            if item.class.as_str() == class_name {
                return Some(referent);
            }
            queue.extend(item.children());
        }
        None
    });
    found.and_then(|referent| Instance::new_opt(inst.dom_id, referent))
}

/// Finds a service by class name: the instance itself, then a direct child of
/// the nearest DataModel (the normal `game.Players` layout), then a dom-wide
/// search for orphaned setups such as `Instance.new("Players")` with no game.
fn find_service(inst: &Instance, class_name: &str) -> Option<Instance> {
    if inst.is_a(class_name) {
        return Some(*inst);
    }
    if let Some(data_model) = inst.find_ancestor(|ancestor| ancestor.class.as_str() == "DataModel")
        && let Some(service) = data_model.find_child(|child| child.class.as_str() == class_name)
    {
        return Some(service);
    }
    find_in_dom(inst, class_name)
}

/// Gets the Workspace of the instance's DataModel, creating it when the
/// DataModel has none yet. Without a DataModel the dom is searched as-is.
fn workspace_of(inst: &Instance) -> Option<Instance> {
    if let Some(data_model) = inst.find_ancestor(|ancestor| ancestor.class.as_str() == "DataModel") {
        if let Some(workspace) = data_model.find_child(|child| child.class.as_str() == WORKSPACE_CLASS)
        {
            return Some(workspace);
        }
        let workspace = Instance::new_in_dom(data_model.dom_id, WORKSPACE_CLASS);
        workspace.set_parent(Some(data_model));
        return Some(workspace);
    }
    find_in_dom(inst, WORKSPACE_CLASS)
}

/* ------------------------------------------------------------------ */
/* Generic property fallback                                           */
/* ------------------------------------------------------------------ */

/*
    Field getters/setters are registered once on the shared Instance userdata
    and are consulted before the generic property path, for every instance
    class. Most Humanoid property names are Humanoid-only, but some are shared:
    State (WeldConstraint), HeadColor and friends (BodyColors), HeightScale /
    WidthScale (ChatWindowConfiguration, Trail), HeadScale (Camera).

    These two functions mirror the generic property get/set in `base.rs`
    exactly, so a shadowed class keeps the behaviour it had before. They are
    only reached for classes other than the one a field specialises for.
*/

pub(crate) fn generic_property_get(lua: &Lua, this: &Instance, prop_name: &str) -> LuaResult<LuaValue> {
    let Some(info) = find_property_info(this.class_name, prop_name) else {
        return Err(LuaError::RuntimeError(format!(
            "{prop_name} is not a valid member of {}",
            instance_error_display(this)
        )));
    };

    if let Some(prop) = this.get_property(prop_name) {
        return match prop {
            DomValue::Enum(value) => {
                let enum_name = info.enum_name.ok_or_else(|| {
                    LuaError::RuntimeError(format!(
                        "Failed to get property '{prop_name}' - encountered unknown enum"
                    ))
                })?;
                let item = EnumItem::from_enum_name_and_value(&enum_name, value.to_u32())
                    .ok_or_else(|| {
                        LuaError::RuntimeError(format!(
                            "Failed to get property '{prop_name}' - Enum.{enum_name} does not contain numeric value {}",
                            value.to_u32()
                        ))
                    })?;
                enum_item_to_lua(lua, item)
            }
            DomValue::Ref(referent) => {
                opt_instance_to_lua(lua, Instance::new_opt(this.dom_id, referent))
            }
            prop => Ok(LuaValue::dom_value_to_lua(lua, &prop)?),
        };
    }
    if let Some(prop) = migration::get(this, &info) {
        return Ok(LuaValue::dom_value_to_lua(lua, &prop)?);
    }
    if let (Some(enum_name), Some(enum_value)) = (info.enum_name.clone(), info.enum_default) {
        let item = EnumItem::from_enum_name_and_value(&enum_name, enum_value).ok_or_else(|| {
            LuaError::RuntimeError(format!(
                "Failed to get property '{prop_name}' - Enum.{enum_name} does not contain numeric value {enum_value}"
            ))
        })?;
        return enum_item_to_lua(lua, item);
    }
    if let Some(enum_name) = info.enum_name.as_deref() {
        // Enum type without a stored default: answer the zero-valued item.
        let fallback = Enum::from_name(enum_name)
            .and_then(|family| {
                family
                    .canonical_items()
                    .into_iter()
                    .map(|(_, value)| value)
                    .min()
            })
            .unwrap_or(0);
        if let Some(item) = EnumItem::from_enum_name_and_value(enum_name, fallback) {
            return enum_item_to_lua(lua, item);
        }
    }
    if let Some(default) = info.value_default {
        return Ok(LuaValue::dom_value_to_lua(lua, default)?);
    }
    if info.value_type.is_some() {
        if info.value_type == Some(DomType::Ref) {
            return Ok(LuaValue::Nil);
        }
        if let Some(zero) = info.value_type.and_then(zero_variant) {
            return Ok(LuaValue::dom_value_to_lua(lua, &zero)?);
        }
        return Err(LuaError::RuntimeError(format!(
            "Failed to get property '{prop_name}' - missing default value"
        )));
    }
    Err(LuaError::RuntimeError(format!(
        "Failed to get property '{prop_name}' - malformed property info"
    )))
}

pub(crate) fn generic_property_set(
    lua: &Lua,
    this: &Instance,
    prop_name: &str,
    value: LuaValue,
) -> LuaResult<()> {
    let Some(info) = find_property_info(this.class_name, prop_name) else {
        return Err(LuaError::RuntimeError(format!(
            "{prop_name} is not a valid member of {}",
            instance_error_display(this)
        )));
    };

    if let Some(enum_name) = info.enum_name {
        let given = match value {
            LuaValue::UserData(ud) => ud.borrow::<EnumItem>()?.clone(),
            other => {
                return Err(LuaError::RuntimeError(format!(
                    "Failed to set property '{prop_name}' - expected Enum.{enum_name}, got {}",
                    lua_type_name(&other)
                )));
            }
        };
        if given.parent.desc.name != enum_name {
            return Err(LuaError::RuntimeError(format!(
                "Failed to set property '{prop_name}' - expected Enum.{enum_name}, got Enum.{}",
                given.parent.desc.name
            )));
        }
        let old_value = match this.get_property(prop_name) {
            Some(DomValue::Enum(value)) => Some(value.to_u32()),
            Some(DomValue::EnumItem(item)) => Some(item.value),
            _ => info.enum_default,
        };
        if old_value == Some(given.value) {
            return Ok(());
        }
        this.set_property(prop_name, DomValue::EnumItem(given.into()));
        return defer_property_changed(lua, *this, prop_name);
    }

    let Some(dom_type) = info.value_type else {
        return Err(LuaError::RuntimeError(format!(
            "Failed to set property '{prop_name}' - malformed property info"
        )));
    };
    let dom_value = value.lua_to_dom_value(lua, Some(dom_type))?;
    if let Some(property_migration) = info.migration {
        migration::set(this, prop_name, property_migration, dom_value)?;
        return defer_property_changed(lua, *this, prop_name);
    }
    if this.get_property(prop_name) == Some(dom_value.clone()) {
        return Ok(());
    }
    this.set_property(prop_name, dom_value);
    defer_property_changed(lua, *this, prop_name)
}

/* ------------------------------------------------------------------ */
/* Argument helpers                                                    */
/* ------------------------------------------------------------------ */

fn lua_type_name(value: &LuaValue) -> String {
    match value {
        LuaValue::Nil => "nil".to_string(),
        LuaValue::Boolean(_) => "boolean".to_string(),
        LuaValue::String(_) => "string".to_string(),
        LuaValue::Number(_) | LuaValue::Integer(_) => "number".to_string(),
        LuaValue::Table(_) => "Array".to_string(),
        LuaValue::Function(_) => "function".to_string(),
        LuaValue::Thread(_) => "thread".to_string(),
        LuaValue::UserData(ud) => {
            if let Ok(inst) = ud.borrow::<Instance>() {
                return inst.get_class_name().to_string();
            }
            if ud.borrow::<EnumItem>().is_ok() {
                return "EnumItem".to_string();
            }
            "userdata".to_string()
        }
        _ => "userdata".to_string(),
    }
}

fn lua_number(value: &LuaValue) -> Option<f64> {
    match value {
        LuaValue::Number(number) => Some(*number),
        LuaValue::Integer(integer) => Some(*integer as f64),
        _ => None,
    }
}

/// Number argument for property setters, through the same conversion the
/// generic property path uses so a bad value produces the same error.
fn number_arg(lua: &Lua, value: LuaValue) -> LuaResult<f64> {
    match value.lua_to_dom_value(lua, Some(DomType::Float32))? {
        DomValue::Float32(number) => Ok(f64::from(number)),
        DomValue::Float64(number) => Ok(number),
        DomValue::Int32(number) => Ok(f64::from(number)),
        DomValue::Int64(number) => Ok(number as f64),
        _ => Err(LuaError::RuntimeError("expected number".to_string())),
    }
}

/// Number argument for methods, with the engine's argument error shape.
fn method_number_arg(value: LuaValue, index: usize, member: &str) -> LuaResult<f64> {
    match value {
        LuaValue::Number(number) => Ok(number),
        LuaValue::Integer(integer) => Ok(integer as f64),
        other => Err(LuaError::RuntimeError(format!(
            "invalid argument #{index} to '{member}' (number expected, got {})",
            lua_type_name(&other)
        ))),
    }
}

fn method_bool_arg(value: LuaValue, index: usize, member: &str) -> LuaResult<bool> {
    match value {
        LuaValue::Boolean(value) => Ok(value),
        other => Err(LuaError::RuntimeError(format!(
            "invalid argument #{index} to '{member}' (boolean expected, got {})",
            lua_type_name(&other)
        ))),
    }
}

fn string_arg(value: LuaValue, index: usize, member: &str) -> LuaResult<String> {
    match value {
        LuaValue::String(string) => Ok(string.to_string_lossy().to_owned()),
        other => Err(LuaError::RuntimeError(format!(
            "invalid argument #{index} to '{member}' (string expected, got {})",
            lua_type_name(&other)
        ))),
    }
}

fn enum_item_arg(value: LuaValue, family: &str, member: &str) -> LuaResult<EnumItem> {
    let got = lua_type_name(&value);
    let ud = match value {
        LuaValue::UserData(ud) => ud,
        _ => {
            return Err(LuaError::RuntimeError(format!(
                "invalid argument #1 to '{member}' (Enum.{family} expected, got {got})"
            )));
        }
    };
    let item = match ud.borrow::<EnumItem>() {
        Ok(item) => item.clone(),
        Err(_) => {
            return Err(LuaError::RuntimeError(format!(
                "invalid argument #1 to '{member}' (Enum.{family} expected, got {got})"
            )));
        }
    };
    if item.parent.desc.name != family {
        return Err(LuaError::RuntimeError(format!(
            "invalid argument #1 to '{member}' (Enum.{family} expected, got Enum.{})",
            item.parent.desc.name
        )));
    }
    Ok(item)
}

fn instance_arg(value: LuaValue, index: usize, member: &str) -> LuaResult<Option<Instance>> {
    match value {
        LuaValue::Nil => Ok(None),
        LuaValue::UserData(ud) => match ud.borrow::<Instance>() {
            Ok(inst) => Ok(Some(*inst)),
            Err(_) => Err(LuaError::RuntimeError(format!(
                "invalid argument #{index} to '{member}' (Instance expected, got userdata)"
            ))),
        },
        other => Err(LuaError::RuntimeError(format!(
            "invalid argument #{index} to '{member}' (Instance expected, got {})",
            lua_type_name(&other)
        ))),
    }
}

fn table_arg(value: LuaValue, index: usize, member: &str) -> LuaResult<LuaTable> {
    match value {
        LuaValue::Table(table) => Ok(table),
        other => Err(LuaError::RuntimeError(format!(
            "invalid argument #{index} to '{member}' (table expected, got {})",
            lua_type_name(&other)
        ))),
    }
}

/* ------------------------------------------------------------------ */
/* Humanoid state properties                                           */
/* ------------------------------------------------------------------ */

fn health_of(inst: &Instance) -> f32 {
    read_f32(inst, "Health").unwrap_or(DEFAULT_HEALTH)
}

fn max_health_of(inst: &Instance) -> f32 {
    read_f32(inst, "MaxHealth").unwrap_or(DEFAULT_MAX_HEALTH)
}

fn walk_speed_of(inst: &Instance) -> f32 {
    read_f32(inst, "WalkSpeed").unwrap_or(DEFAULT_WALK_SPEED)
}

fn jump_power_of(inst: &Instance) -> f32 {
    read_f32(inst, "JumpPower").unwrap_or(DEFAULT_JUMP_POWER)
}

fn jump_height_of(inst: &Instance) -> f32 {
    read_f32(inst, "JumpHeight").unwrap_or(DEFAULT_JUMP_HEIGHT)
}

fn hip_height_of(inst: &Instance) -> f32 {
    read_f32(inst, "HipHeight").unwrap_or(DEFAULT_HIP_HEIGHT)
}

fn move_direction_of(inst: &Instance) -> DomVector3 {
    match inst.get_property("MoveDirection") {
        Some(DomValue::Vector3(value)) => value,
        _ => DomVector3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
    }
}

/// Gravity of the Workspace this Humanoid lives under, else the engine
/// default. The JumpHeight/JumpPower conversion depends on it.
fn gravity_of(inst: &Instance) -> f32 {
    // A destroyed instance has no dom entry for the ancestry walk, and a
    // deferred signal handler may have destroyed it since the setter ran.
    if inst.is_destroyed() {
        return DEFAULT_GRAVITY;
    }
    // One dom borrow for the walk and the property read.
    inst.with_dom(|dom| {
        let Some(this) = dom.get_by_ref(inst.dom_ref) else {
            return DEFAULT_GRAVITY;
        };
        let mut ancestor_ref = this.parent();
        while ancestor_ref != dom.root_ref() {
            let Some(ancestor) = dom.get_by_ref(ancestor_ref) else {
                break;
            };
            if ancestor.class.as_str() == WORKSPACE_CLASS {
                return match ancestor.properties.get(&ustr("Gravity")) {
                    Some(DomValue::Float32(value)) => *value,
                    Some(DomValue::Float64(value)) => *value as f32,
                    Some(DomValue::Int32(value)) => *value as f32,
                    Some(DomValue::Int64(value)) => *value as f32,
                    _ => DEFAULT_GRAVITY,
                };
            }
            ancestor_ref = ancestor.parent();
        }
        DEFAULT_GRAVITY
    })
}

fn set_health(lua: &Lua, inst: &Instance, amount: f64) -> LuaResult<()> {
    let max = max_health_of(inst).max(0.0);
    let old = health_of(inst);
    let new = (amount as f32).clamp(0.0, max);
    if old == new {
        return Ok(());
    }
    inst.set_property("Health", DomValue::Float32(new));
    defer_property_changed(lua, *inst, "Health")?;
    defer_signal(
        lua,
        *inst,
        "event:HealthChanged",
        &[LuaValue::Number(f64::from(new))],
    )?;

    // The died latch only matters at the 0 boundary: it is set when Health
    // reaches 0 and cleared when it leaves 0, so a set that keeps Health
    // positive (old > 0) can neither need it nor change it.
    if new <= 0.0 {
        let state = state_of(lua, inst)?;
        let died = state.get::<bool>("died").unwrap_or(false);
        if !died {
            state.set("died", true)?;
            let dead = EnumItem::from_enum_name_and_name(STATE_ENUM, STATE_DEAD);
            if let Some(dead) = &dead {
                set_state(lua, inst, dead)?;
            }
            // Humanoid.yaml Died: "If the Dead HumanoidStateType is disabled
            // it will not fire."
            let can_die = match &dead {
                Some(dead) => state_enabled(lua, inst, dead.value)?,
                None => true,
            };
            if can_die {
                defer_signal(lua, *inst, "event:Died", &[])?;
            }
            // A Player-owned character respawns on its own timer; a bare
            // Humanoid has no owner and is left dead.
            schedule_player_respawn(lua, inst)?;
        }
    } else if old <= 0.0 {
        let state = state_of(lua, inst)?;
        if state.get::<bool>("died").unwrap_or(false) {
            state.set("died", false)?;
        }
    }
    Ok(())
}

fn set_max_health(lua: &Lua, inst: &Instance, amount: f64) -> LuaResult<()> {
    let amount = amount as f32;
    // Preserve NaN like the engine's clamp would; only negatives are clamped.
    let new = if amount < 0.0 { 0.0 } else { amount };
    if write_f32(lua, *inst, "MaxHealth", new)? {
        let health = health_of(inst);
        if health > new {
            set_health(lua, inst, f64::from(new))?;
        } else {
            // Humanoid.yaml HealthChanged: the event also fires when
            // MaxHealth is set, even though Health itself did not change.
            defer_signal(
                lua,
                *inst,
                "event:HealthChanged",
                &[LuaValue::Number(f64::from(health))],
            )?;
        }
    }
    Ok(())
}

fn set_walk_speed(lua: &Lua, inst: &Instance, amount: f64) -> LuaResult<()> {
    let clamped = (amount as f32).clamp(-MAX_WALK_SPEED, MAX_WALK_SPEED);
    write_f32(lua, *inst, "WalkSpeed", clamped)?;
    Ok(())
}

fn set_jump_power(lua: &Lua, inst: &Instance, amount: f64) -> LuaResult<()> {
    // Humanoid.yaml: JumpPower is "constrained between 0 and 1000".
    let power = (amount as f32).clamp(0.0, 1000.0);
    write_f32(lua, *inst, "JumpPower", power)?;
    let gravity = gravity_of(inst);
    if gravity > 0.0 {
        // Documented relation: JumpHeight = JumpPower^2 / (2 * Workspace.Gravity)
        write_f32(lua, *inst, "JumpHeight", power * power / (2.0 * gravity))?;
    }
    Ok(())
}

fn set_jump_height(lua: &Lua, inst: &Instance, amount: f64) -> LuaResult<()> {
    let height = (amount as f32).max(0.0);
    write_f32(lua, *inst, "JumpHeight", height)?;
    let gravity = gravity_of(inst);
    if gravity > 0.0 {
        // Inverse of the relation above, used when UseJumpPower is false.
        // JumpPower stays inside its documented 0..1000 range.
        let power = (2.0 * gravity * height).sqrt().clamp(0.0, 1000.0);
        write_f32(lua, *inst, "JumpPower", power)?;
    }
    Ok(())
}

/* ------------------------------------------------------------------ */
/* Humanoid state machine                                              */
/* ------------------------------------------------------------------ */

fn state_item(lua: &Lua, inst: &Instance) -> LuaResult<EnumItem> {
    let state = state_of(lua, inst)?;
    let value = state.get::<Option<u32>>("state").unwrap_or(None);
    if let Some(item) = value.and_then(|value| EnumItem::from_enum_name_and_value(STATE_ENUM, value))
    {
        return Ok(item);
    }
    EnumItem::from_enum_name_and_name(STATE_ENUM, STATE_NONE)
        .ok_or_else(|| LuaError::RuntimeError(format!("Enum.{STATE_ENUM}.{STATE_NONE} is missing")))
}

fn default_state_enabled(value: u32) -> bool {
    match EnumItem::from_enum_name_and_value(STATE_ENUM, value) {
        Some(item) => item.name != STATE_NONE,
        None => true,
    }
}

fn state_enabled(lua: &Lua, inst: &Instance, value: u32) -> LuaResult<bool> {
    let state = state_of(lua, inst)?;
    if let Ok(overrides) = state.get::<LuaTable>("state_enabled")
        && let Ok(Some(enabled)) = overrides.get::<Option<bool>>(value)
    {
        return Ok(enabled);
    }
    Ok(default_state_enabled(value))
}

/// Sets the current state without consulting the enabled matrix (used by the
/// death path) and raises StateChanged.
fn set_state(lua: &Lua, inst: &Instance, item: &EnumItem) -> LuaResult<()> {
    let state = state_of(lua, inst)?;
    let old_value = state.get::<Option<u32>>("state").unwrap_or(None);
    if old_value == Some(item.value) {
        return Ok(());
    }
    state.set("state", item.value)?;
    // A missing old state reads as Enum.HumanoidStateType.None, the state a
    // fresh Humanoid reports from GetState.
    let old_item = old_value
        .and_then(|value| EnumItem::from_enum_name_and_value(STATE_ENUM, value))
        .or_else(|| EnumItem::from_enum_name_and_name(STATE_ENUM, STATE_NONE));
    let old_item = match old_item {
        Some(old) => enum_item_to_lua(lua, old)?,
        None => LuaValue::Nil,
    };
    let new_item = enum_item_to_lua(lua, item.clone())?;
    defer_signal(lua, *inst, "event:StateChanged", &[old_item, new_item])
}

/* ------------------------------------------------------------------ */
/* Animation                                                           */
/* ------------------------------------------------------------------ */

/// Handle to one animation track. The track's state lives in the owning
/// Animator's runtime table, so the same track is seen from Humanoid and
/// Animator paths, and the userdata itself holds no Lua references.
#[derive(Debug, Clone)]
struct AnimationTrack {
    owner: String,
    id: u64,
}

fn track_entry(lua: &Lua, track: &AnimationTrack) -> LuaResult<LuaTable> {
    let runtime = runtime(lua)?;
    let state = runtime.get::<LuaTable>(track.owner.as_str())?;
    let tracks = state.get::<LuaTable>("tracks")?;
    tracks.get::<LuaTable>(track.id)
}

/// Canonical userdata for a track, interned weakly so repeated reads return
/// the identical object without keeping it alive.
fn track_userdata(lua: &Lua, owner: &str, id: u64) -> LuaResult<LuaValue> {
    let cache = interning_cache(lua, TRACK_CACHE_KEY)?;
    let key = format!("{owner}:{id}");
    if let Ok(LuaValue::UserData(existing)) = cache.get::<LuaValue>(key.as_str()) {
        return Ok(LuaValue::UserData(existing));
    }
    let userdata = lua.create_userdata(AnimationTrack {
        owner: owner.to_string(),
        id,
    })?;
    cache.set(key.as_str(), &userdata)?;
    Ok(LuaValue::UserData(userdata))
}

fn find_animator(inst: &Instance) -> Option<Instance> {
    if inst.is_a(ANIMATOR_CLASS) {
        return Some(*inst);
    }
    inst.find_child(|child| child.class == ANIMATOR_CLASS)
}

fn find_or_create_animator(inst: &Instance) -> Instance {
    if let Some(animator) = find_animator(inst) {
        return animator;
    }
    // Create the Animator inside this instance's dom so parenting it below
    // stays within the dom (no cross-dom transfer).
    let animator = Instance::new_in_dom(inst.dom_id, ANIMATOR_CLASS);
    let _ = animator.set_parent(Some(*inst));
    animator
}

fn create_track(lua: &Lua, animator: Instance, animation: Instance) -> LuaResult<LuaValue> {
    let state = state_of(lua, &animator)?;
    let tracks = sub_table(lua, &state, "tracks")?;
    let id = tracks.raw_len() as u64 + 1;

    let entry = lua.create_table()?;
    entry.set("id", id)?;
    entry.set("playing", false)?;
    entry.set("speed", 1.0)?;
    entry.set("weight", 1.0)?;
    entry.set("looped", false)?;
    let display_name = if animation.is_destroyed() {
        animation.get_class_name().to_string()
    } else {
        animation.get_name()
    };
    entry.set("name", format!("AnimationTrack ({display_name})"))?;
    entry.set("animation", instance_to_lua(lua, animation)?)?;
    // The Animator anchors the track's RBXScriptSignals (KeyframeReached,
    // Stopped): signals are interned per instance + kind, so keeping the
    // Animator here lets the track hand out real signal userdata.
    entry.set("animator", instance_to_lua(lua, animator)?)?;
    tracks.set(id, &entry)?;

    track_userdata(lua, &instance_key(&animator), id)
}

fn track_animator(lua: &Lua, track: &AnimationTrack) -> LuaResult<Instance> {
    let entry = track_entry(lua, track)?;
    let animator: LuaAnyUserData = entry.get("animator")?;
    let instance = *animator.borrow::<Instance>()?;
    Ok(instance)
}

fn track_signal(lua: &Lua, track: &AnimationTrack, kind: &str) -> LuaResult<LuaValue> {
    let animator = track_animator(lua, track)?;
    signals::get_signal(
        lua,
        animator,
        &format!("track:{}:{kind}", track.id),
        kind,
    )
}

fn fire_track_signal(
    lua: &Lua,
    track: &AnimationTrack,
    kind: &str,
    args: &[LuaValue],
) -> LuaResult<()> {
    let animator = track_animator(lua, track)?;
    signals::fire(lua, animator, &format!("track:{}:{kind}", track.id), args);
    Ok(())
}

fn animation_load(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let value = values.first().cloned().unwrap_or(LuaValue::Nil);
    let animation = instance_arg(value.clone(), 1, "LoadAnimation")?.ok_or_else(|| {
        LuaError::RuntimeError(format!(
            "invalid argument #1 to 'LoadAnimation' (Animation expected, got {})",
            lua_type_name(&value)
        ))
    })?;
    if !animation.is_a(ANIMATION_CLASS) {
        return Err(LuaError::RuntimeError(format!(
            "invalid argument #1 to 'LoadAnimation' (Animation expected, got {})",
            animation.get_class_name()
        )));
    }
    let animator = find_or_create_animator(this);
    create_track(lua, animator, animation)
}

fn playing_tracks(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<LuaValue> {
    let out = lua.create_table()?;
    if let Some(animator) = find_animator(this)
        && let Ok(state) = state_of(lua, &animator)
        && let Ok(tracks) = state.get::<LuaTable>("tracks")
    {
        let owner = instance_key(&animator);
        for pair in tracks.sequence_values::<LuaTable>() {
            let entry = pair?;
            let destroyed = entry.get::<bool>("destroyed").unwrap_or(false);
            if entry.get::<bool>("playing").unwrap_or(false) && !destroyed {
                let id = entry.get::<u64>("id").unwrap_or(0);
                out.push(track_userdata(lua, &owner, id)?)?;
            }
        }
    }
    Ok(LuaValue::Table(out))
}

impl LuaUserData for AnimationTrack {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "AnimationTrack");
        fields.add_field_method_get("Name", |lua, this| {
            track_entry(lua, this)?.get::<String>("name")
        });
        fields.add_field_method_get("IsPlaying", |lua, this| {
            Ok(track_entry(lua, this)?
                .get::<bool>("playing")
                .unwrap_or(false))
        });
        fields.add_field_method_get("Speed", |lua, this| {
            Ok(track_entry(lua, this)?.get::<f64>("speed").unwrap_or(1.0))
        });
        fields.add_field_method_get("Weight", |lua, this| {
            Ok(track_entry(lua, this)?.get::<f64>("weight").unwrap_or(1.0))
        });
        fields.add_field_method_get("Looped", |lua, this| {
            Ok(track_entry(lua, this)?.get::<bool>("looped").unwrap_or(false))
        });
        fields.add_field_method_get("Length", |lua, this| {
            let _ = track_entry(lua, this)?;
            // Animation assets are never loaded in this runtime, so there is
            // no duration to report: the engine also reads 0 for a track
            // whose AnimationId has not loaded. A loaded asset would give the
            // real clip length.
            Ok(0.0)
        });
        // No animation clock runs, so a track never advances past its start.
        fields.add_field_method_get("TimePosition", |lua, this| {
            let _ = track_entry(lua, this)?;
            Ok(0.0)
        });
        // Real RBXScriptSignals: KeyframeReached needs a loaded asset with
        // keyframes and never fires here; Stopped fires from Stop/Destroy.
        fields.add_field_method_get("KeyframeReached", |lua, this| {
            track_signal(lua, this, "KeyframeReached")
        });
        fields.add_field_method_get("Stopped", |lua, this| {
            track_signal(lua, this, "Stopped")
        });
        fields.add_field_method_get("Animation", |lua, this| {
            track_entry(lua, this)?.get::<LuaValue>("animation")
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Play", |lua, this, args: LuaMultiValue| {
            let entry = track_entry(lua, this)?;
            // A destroyed track is inert: it stays out of the playing lists.
            if entry.get::<bool>("destroyed").unwrap_or(false) {
                return Ok(());
            }
            let values = args.into_vec();
            if let Some(weight) = values.get(1).and_then(lua_number) {
                entry.set("weight", weight)?;
            }
            if let Some(speed) = values.get(2).and_then(lua_number) {
                entry.set("speed", speed)?;
            }
            entry.set("playing", true)?;
            Ok(())
        });
        methods.add_method("Stop", |lua, this, _args: LuaMultiValue| {
            let entry = track_entry(lua, this)?;
            let was_playing = entry.get::<bool>("playing").unwrap_or(false);
            entry.set("playing", false)?;
            entry.set("speed", 1.0)?;
            entry.set("weight", 1.0)?;
            if was_playing {
                fire_track_signal(lua, this, "Stopped", &[])?;
            }
            Ok(())
        });
        methods.add_method("Pause", |lua, this, _args: LuaMultiValue| {
            track_entry(lua, this)?.set("playing", false)?;
            Ok(())
        });
        methods.add_method("Resume", |lua, this, _args: LuaMultiValue| {
            let entry = track_entry(lua, this)?;
            if entry.get::<bool>("destroyed").unwrap_or(false) {
                return Ok(());
            }
            entry.set("playing", true)?;
            Ok(())
        });
        // `AdjustSpeed(speed = 1)` - the argument is optional in the engine.
        methods.add_method("AdjustSpeed", |lua, this, speed: Option<f64>| {
            track_entry(lua, this)?.set("speed", speed.unwrap_or(1.0))?;
            Ok(())
        });
        methods.add_method(
            "AdjustWeight",
            |lua, this, (weight, _fade): (f64, Option<f64>)| {
                track_entry(lua, this)?.set("weight", weight)?;
                Ok(())
            },
        );
        // AnimationTrack is an Instance in the engine, so Destroy exists and
        // ends the track. Dropping the entry would recycle ids, so the entry
        // is flagged instead and kept out of every playing list.
        methods.add_method("Destroy", |lua, this, _args: LuaMultiValue| {
            let entry = track_entry(lua, this)?;
            let was_playing = entry.get::<bool>("playing").unwrap_or(false);
            entry.set("playing", false)?;
            entry.set("destroyed", true)?;
            if was_playing {
                fire_track_signal(lua, this, "Stopped", &[])?;
            }
            Ok(())
        });
    }
}

/* ------------------------------------------------------------------ */
/* HumanoidDescription                                                 */
/* ------------------------------------------------------------------ */

fn description_emotes(lua: &Lua, inst: &Instance) -> LuaResult<LuaTable> {
    let state = state_of(lua, inst)?;
    sub_table(lua, &state, "emotes")
}

fn description_equipped_emotes(lua: &Lua, inst: &Instance) -> LuaResult<LuaTable> {
    let state = state_of(lua, inst)?;
    sub_table(lua, &state, "equipped_emotes")
}

fn fire_description_emotes_changed(lua: &Lua, inst: &Instance) -> LuaResult<()> {
    let emotes = description_emotes(lua, inst)?;
    let snapshot = copy_table(lua, &emotes)?;
    defer_signal(lua, *inst, "event:EmotesChanged", &[LuaValue::Table(snapshot)])
}

fn fire_description_equipped_changed(lua: &Lua, inst: &Instance) -> LuaResult<()> {
    let equipped = description_equipped_emotes(lua, inst)?;
    let snapshot = copy_table(lua, &equipped)?;
    defer_signal(
        lua,
        *inst,
        "event:EquippedEmotesChanged",
        &[LuaValue::Table(snapshot)],
    )
}

fn description_add_emote(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let name = string_arg(values.first().cloned().unwrap_or(LuaValue::Nil), 1, "AddEmote")?;
    let asset_id = method_number_arg(values.get(1).cloned().unwrap_or(LuaValue::Nil), 2, "AddEmote")?;
    description_emotes(lua, this)?.set(name, asset_id)?;
    fire_description_emotes_changed(lua, this)
}

fn description_remove_emote(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let name = string_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        1,
        "RemoveEmote",
    )?;
    description_emotes(lua, this)?.set(name, LuaValue::Nil)?;
    fire_description_emotes_changed(lua, this)
}

fn description_get_emotes(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<LuaValue> {
    let emotes = description_emotes(lua, this)?;
    Ok(LuaValue::Table(copy_table(lua, &emotes)?))
}

fn description_set_emotes(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let source = table_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        1,
        "SetEmotes",
    )?;
    let parsed = lua.create_table()?;
    for pair in source.pairs::<LuaValue, LuaValue>() {
        let (key, value) = pair?;
        let name = string_arg(key, 1, "SetEmotes")?;
        parsed.set(name, method_number_arg(value, 2, "SetEmotes")?)?;
    }
    let state = state_of(lua, this)?;
    state.set("emotes", &parsed)?;
    fire_description_emotes_changed(lua, this)
}

fn description_get_equipped_emotes(
    lua: &Lua,
    this: &Instance,
    _args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let equipped = description_equipped_emotes(lua, this)?;
    Ok(LuaValue::Table(copy_table(lua, &equipped)?))
}

fn description_set_equipped_emotes(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<()> {
    let values = args.into_vec();
    let source = table_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        1,
        "SetEquippedEmotes",
    )?;
    let parsed = lua.create_table()?;
    for pair in source.sequence_values::<LuaValue>() {
        let value = pair?;
        let name = string_arg(value, 1, "SetEquippedEmotes")?;
        parsed.push(name)?;
    }
    let state = state_of(lua, this)?;
    state.set("equipped_emotes", &parsed)?;
    fire_description_equipped_changed(lua, this)
}

/* ------------------------------------------------------------------ */
/* Humanoid methods                                                    */
/* ------------------------------------------------------------------ */

/// The Humanoid's root part: the stored `RootPart` property, else a
/// `HumanoidRootPart` child, else one in the character Model above it. The
/// engine assigns `RootPart` when it assembles a character; a rig built from
/// plain parts gets the same resolution here.
fn root_part_of(humanoid: &Instance) -> Option<Instance> {
    // HumanoidRootPart is not a class - it is a Part *named*
    // "HumanoidRootPart", so match on the name (a class check never hit).
    let is_root_part =
        |child: &rbx_dom_weak::Instance| child.name.as_str() == "HumanoidRootPart";
    read_ref(humanoid, "RootPart")
        .or_else(|| humanoid.find_child(is_root_part))
        .or_else(|| {
            humanoid
                .get_parent()
                .and_then(|parent| parent.find_child(is_root_part))
        })
}

fn has_force_field(parent: &Instance) -> bool {
    parent
        .get_children()
        .into_iter()
        .any(|child| child.is_a("ForceField"))
}

/// Humanoid.yaml TakeDamage: a ForceField protects a Humanoid when it shares
/// the Humanoid's parent, is parented to its RootPart, or is parented to an
/// ancestor other than the Workspace.
fn force_field_protects(humanoid: &Instance) -> bool {
    if humanoid.is_destroyed() {
        return false;
    }
    if let Some(parent) = humanoid.get_parent()
        && has_force_field(&parent)
    {
        return true;
    }
    if let Some(root) = root_part_of(humanoid)
        && !root.is_destroyed()
        && has_force_field(&root)
    {
        return true;
    }
    let mut ancestor = humanoid.get_parent().and_then(|parent| parent.get_parent());
    while let Some(current) = ancestor {
        if !current.is_a(WORKSPACE_CLASS) && has_force_field(&current) {
            return true;
        }
        ancestor = current.get_parent();
    }
    false
}

fn humanoid_move_to(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let location = values.first().cloned().unwrap_or(LuaValue::Nil);
    let part = values.get(1).cloned().unwrap_or(LuaValue::Nil);

    let target = match location.lua_to_dom_value(lua, Some(DomType::Vector3)) {
        Ok(DomValue::Vector3(target)) => target,
        _ => {
            return Err(LuaError::RuntimeError(format!(
                "invalid argument #1 to 'MoveTo' (Vector3 expected, got {})",
                lua_type_name(&location)
            )));
        }
    };
    let part = instance_arg(part, 2, "MoveTo")?;

    if !matches!(this.get_property("WalkToPoint"), Some(DomValue::Vector3(current)) if current == target)
    {
        this.set_property("WalkToPoint", DomValue::Vector3(target));
        defer_property_changed(lua, *this, "WalkToPoint")?;
    }
    // WalkToPart is a real property: a write raises Changed like any other,
    // so the ref path goes through the same change detection as WalkToPoint.
    match part {
        Some(part) => {
            let current = match this.get_property("WalkToPart") {
                Some(DomValue::Ref(current)) => Some(current),
                _ => None,
            };
            if current != Some(part.dom_ref) {
                this.set_property("WalkToPart", DomValue::Ref(part.dom_ref));
                defer_property_changed(lua, *this, "WalkToPart")?;
            }
        }
        None => {
            if this.get_property("WalkToPart").is_some() {
                this.remove_property("WalkToPart");
                defer_property_changed(lua, *this, "WalkToPart")?;
            }
        }
    }

    // Without a root part there is no path to walk, and this runtime does not
    // simulate one: report not-reached instead of pretending to move.
    if root_part_of(this).is_none() {
        defer_signal(
            lua,
            *this,
            "event:MoveToFinished",
            &[LuaValue::Boolean(false)],
        )?;
    }
    Ok(())
}

fn humanoid_take_damage(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let amount = method_number_arg(values.first().cloned().unwrap_or(LuaValue::Nil), 1, "TakeDamage")?;
    // Humanoid.yaml: TakeDamage has no effect (healing included) while a
    // ForceField protects the Humanoid; setting Health directly bypasses it.
    if force_field_protects(this) {
        return Ok(());
    }
    let health = f64::from(health_of(this));
    set_health(lua, this, health - amount)
}

fn humanoid_change_state(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let item = enum_item_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        STATE_ENUM,
        "ChangeState",
    )?;
    if !state_enabled(lua, this, item.value)? {
        return Err(LuaError::RuntimeError(format!(
            "Unable to change state to {item} - state is not enabled"
        )));
    }
    set_state(lua, this, &item)
}

fn humanoid_get_state(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<LuaValue> {
    enum_item_to_lua(lua, state_item(lua, this)?)
}

fn humanoid_get_state_enabled(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let item = enum_item_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        STATE_ENUM,
        "GetStateEnabled",
    )?;
    Ok(LuaValue::Boolean(state_enabled(lua, this, item.value)?))
}

fn humanoid_set_state_enabled(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let item = enum_item_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        STATE_ENUM,
        "SetStateEnabled",
    )?;
    let enabled = method_bool_arg(values.get(1).cloned().unwrap_or(LuaValue::Nil), 2, "SetStateEnabled")?;
    let state = state_of(lua, this)?;
    let overrides = sub_table(lua, &state, "state_enabled")?;
    overrides.set(item.value, enabled)?;
    let item_value = enum_item_to_lua(lua, item)?;
    defer_signal(
        lua,
        *this,
        "event:StateEnabledChanged",
        &[item_value, LuaValue::Boolean(enabled)],
    )
}

fn humanoid_equip_tool(_lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let tool = instance_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        1,
        "EquipTool",
    )?
    .ok_or_else(|| {
        LuaError::RuntimeError(
            "invalid argument #1 to 'EquipTool' (Tool expected, got nil)".to_string(),
        )
    })?;
    if !tool.is_a(TOOL_CLASS) {
        return Err(LuaError::RuntimeError(format!(
            "invalid argument #1 to 'EquipTool' (Tool expected, got {})",
            tool.get_class_name()
        )));
    }
    if let Some(parent) = this.get_parent() {
        let _ = tool.set_parent(Some(parent));
    }
    Ok(())
}

fn humanoid_play_emote(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<bool> {
    let values = args.into_vec();
    let name = string_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        1,
        "PlayEmoteAsync",
    )?;
    let state = state_of(lua, this)?;
    let found = state
        .get::<LuaTable>("emotes")
        .ok()
        .and_then(|emotes| emotes.get::<Option<f64>>(name.as_str()).ok().flatten())
        .is_some();
    if !found {
        return Err(LuaError::RuntimeError(format!(
            "Unable to find emote named '{name}'"
        )));
    }
    Ok(true)
}

/// Description colour property -> R6 body part name. Applying a description
/// recolours the character parts it finds; a Humanoid without a character
/// only stores the description.
const DESCRIPTION_BODY_COLORS: [(&str, &str); 6] = [
    ("HeadColor", "Head"),
    ("TorsoColor", "Torso"),
    ("LeftArmColor", "Left Arm"),
    ("RightArmColor", "Right Arm"),
    ("LeftLegColor", "Left Leg"),
    ("RightLegColor", "Right Leg"),
];

/// The character Model owning a Humanoid: its parent when that is a Model,
/// else the nearest Model ancestor.
fn character_of(humanoid: &Instance) -> Option<Instance> {
    if let Some(parent) = humanoid.get_parent()
        && parent.is_a(MODEL_CLASS)
    {
        return Some(parent);
    }
    humanoid.find_ancestor(|ancestor| ancestor.class.as_str() == MODEL_CLASS)
}

fn apply_description_to_character(
    lua: &Lua,
    humanoid: &Instance,
    description: &Instance,
) -> LuaResult<()> {
    let Some(character) = character_of(humanoid) else {
        return Ok(());
    };
    for (color_property, part_name) in DESCRIPTION_BODY_COLORS {
        let color = match description.get_property(color_property) {
            Some(DomValue::Color3(color)) => color,
            _ => DEFAULT_BODY_COLOR,
        };
        let Some(part) = character.find_child(|child| child.name.as_str() == part_name) else {
            continue;
        };
        set_part_color(&part, color);
        defer_property_changed(lua, part, "Color")?;
        defer_property_changed(lua, part, "BrickColor")?;
    }
    Ok(())
}

/// Builds a HumanoidDescription from the colours of the current character,
/// used when GetAppliedDescription runs without a prior ApplyDescription.
fn description_from_character(humanoid: &Instance) -> Instance {
    let description = Instance::new_orphaned(DESCRIPTION_CLASS);
    let Some(character) = character_of(humanoid) else {
        return description;
    };
    for (color_property, part_name) in DESCRIPTION_BODY_COLORS {
        let color = character
            .find_child(|child| child.name.as_str() == part_name)
            .and_then(|part| match part.get_property("Color") {
                Some(DomValue::Color3(color)) => Some(color),
                _ => None,
            });
        if let Some(color) = color {
            description.set_property(color_property, DomValue::Color3(color));
        }
    }
    description
}

fn humanoid_apply_description(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<()> {
    let values = args.into_vec();
    let value = values.first().cloned().unwrap_or(LuaValue::Nil);
    let description = instance_arg(value, 1, "ApplyDescription")?.ok_or_else(|| {
        LuaError::RuntimeError(
            "invalid argument #1 to 'ApplyDescription' (HumanoidDescription expected, got nil)"
                .to_string(),
        )
    })?;
    if !description.is_a(DESCRIPTION_CLASS) {
        return Err(LuaError::RuntimeError(format!(
            "invalid argument #1 to 'ApplyDescription' (HumanoidDescription expected, got {})",
            description.get_class_name()
        )));
    }

    let state = state_of(lua, this)?;
    let snapshot = description.clone_instance();
    state.set("applied_description", instance_to_lua(lua, snapshot)?)?;
    let emotes = description_emotes(lua, &description)?;
    state.set("emotes", copy_table(lua, &emotes)?)?;
    let equipped = description_equipped_emotes(lua, &description)?;
    state.set("equipped_emotes", copy_table(lua, &equipped)?)?;
    // The engine applies appearance too: recolour the R6 body parts that
    // exist on the character (a bare Humanoid just records the description).
    apply_description_to_character(lua, this, &description)?;
    Ok(())
}

fn humanoid_get_applied_description(
    lua: &Lua,
    this: &Instance,
    _args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let state = state_of(lua, this)?;
    let source = state
        .get::<LuaAnyUserData>("applied_description")
        .ok()
        .and_then(|ud| ud.borrow::<Instance>().ok().map(|inst| *inst));
    let description = match source {
        Some(source) if !source.is_destroyed() => source.clone_instance(),
        // Nothing was applied: report the current body, not an empty shell.
        _ => description_from_character(this),
    };
    let description_state = state_of(lua, &description)?;
    if let Ok(emotes) = state.get::<LuaTable>("emotes") {
        description_state.set("emotes", copy_table(lua, &emotes)?)?;
    }
    if let Ok(equipped) = state.get::<LuaTable>("equipped_emotes") {
        description_state.set("equipped_emotes", copy_table(lua, &equipped)?)?;
    }
    instance_to_lua(lua, description)
}

/* ------------------------------------------------------------------ */
/* Player / character simulation                                      */
/* ------------------------------------------------------------------ */

/*
    The engine's Players service owns the local Player and spawns its
    character. This runtime has no networking or identity backend, so the
    simulation is explicit:

    - `Players:CreateLocalPlayer(userId, isTeleport)` creates the local
      Player, sets `Players.LocalPlayer` and fires `PlayerAdded`. The
      `isTeleport` argument is accepted and ignored (there is nothing to
      teleport), and `LocalPlayer` is a singleton, so a second call returns
      the first player instead of creating another.
    - `Player:LoadCharacter()` builds a static R6-style rig in Workspace - a
      Model with `Humanoid`, `HumanoidRootPart`, `Head`, `Torso`,
      `Left Arm`, `Right Arm`, `Left Leg`, `Right Leg` - points
      `Player.Character` at it, then fires `CharacterAdded` and
      `CharacterAppearanceLoaded`. There is no appearance pipeline, so the
      appearance event always follows the added event.
    - A dead character stays in Workspace (nothing breaks its joints). When
      its Humanoid reaches Health 0 and the character belongs to a Player,
      the Player respawns after `Players.RespawnTime` seconds through a
      `task.delay` timer, if `Players.CharacterAutoLoads` is true. Every load
      invalidates pending timers, and each new character has a fresh
      Humanoid (and therefore a fresh Died latch).
*/

fn local_player(players: &Instance) -> Option<Instance> {
    read_ref(players, "LocalPlayer").filter(|player| !player.is_destroyed())
}

fn players_local_player(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    opt_instance_to_lua(lua, local_player(this))
}

fn players_set_local_player(_lua: &Lua, _this: &Instance, _value: LuaValue) -> LuaResult<()> {
    Err(LuaError::RuntimeError(
        "Unable to assign property LocalPlayer. Property is read only".to_string(),
    ))
}

fn players_get_players(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<LuaValue> {
    let players: Vec<Instance> = this
        .get_children()
        .into_iter()
        .filter(|child| child.is_a(PLAYER_CLASS))
        .collect();
    instances_to_lua(lua, players)
}

fn players_get_player_from_character(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let character = instance_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        1,
        "GetPlayerFromCharacter",
    )?;
    let Some(character) = character else {
        return Ok(LuaValue::Nil);
    };
    let player = this.find_child(|child| {
        matches!(
            child.properties.get(&ustr("Character")),
            Some(DomValue::Ref(referent)) if *referent == character.dom_ref
        )
    });
    opt_instance_to_lua(lua, player)
}

fn players_get_player_by_user_id(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let user_id = method_number_arg(
        values.first().cloned().unwrap_or(LuaValue::Nil),
        1,
        "GetPlayerByUserId",
    )? as i64;
    let player = this.find_child(|child| {
        matches!(
            child.properties.get(&ustr("UserId")),
            Some(DomValue::Int64(id)) if *id == user_id
        )
    });
    opt_instance_to_lua(lua, player)
}

fn players_create_local_player(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    let values = args.into_vec();
    let user_id = match values.first().cloned().unwrap_or(LuaValue::Nil) {
        LuaValue::Nil => -1,
        value => method_number_arg(value, 1, "CreateLocalPlayer")? as i64,
    };
    match values.get(1).cloned().unwrap_or(LuaValue::Nil) {
        LuaValue::Nil => {}
        value => {
            method_bool_arg(value, 2, "CreateLocalPlayer")?;
        }
    }

    if let Some(existing) = local_player(this) {
        return instance_to_lua(lua, existing);
    }

    let player = Instance::new_in_dom(this.dom_id, PLAYER_CLASS);
    player.set_name("Player");
    player.set_property("DisplayName", DomValue::String("Player".to_string()));
    player.set_property("UserId", DomValue::Int64(user_id));
    player.set_parent(Some(*this));

    this.set_property("LocalPlayer", DomValue::Ref(player.dom_ref));
    defer_property_changed(lua, *this, "LocalPlayer")?;
    let player_value = instance_to_lua(lua, player)?;
    defer_signal(
        lua,
        *this,
        "event:PlayerAdded",
        std::slice::from_ref(&player_value),
    )?;

    // Joining with CharacterAutoLoads on spawns a character, like the engine.
    if read_bool(this, "CharacterAutoLoads").unwrap_or(true) {
        load_character(lua, &player)?;
    }
    Ok(player_value)
}

fn spawn_position(player: &Instance) -> DomVector3 {
    if let Some(part) = read_ref(player, "RespawnLocation")
        && !part.is_destroyed()
        && let Some(DomValue::CFrame(cframe)) = part.get_property("CFrame")
    {
        return offset_position(cframe.position, 0.0, 3.0);
    }
    if let Some(workspace) = workspace_of(player)
        && let Some(spawn) = workspace.find_child(|child| child.class.as_str() == SPAWN_LOCATION_CLASS)
        && let Some(DomValue::CFrame(cframe)) = spawn.get_property("CFrame")
    {
        return offset_position(cframe.position, 0.0, 3.0);
    }
    DomVector3::new(0.0, 3.0, 0.0)
}

fn character_part(model: &Instance, name: &str, size: DomVector3, position: DomVector3) -> Instance {
    let part = Instance::new_in_dom(model.dom_id, "Part");
    part.set_name(name);
    part.set_property("Size", DomValue::Vector3(size));
    part.set_property("CFrame", part_cframe(position));
    part.set_parent(Some(*model));
    part
}

/// Builds the static R6-style rig: a Model named after the Player with a
/// Humanoid, an Animator, a HumanoidRootPart and the six R6 body parts,
/// positioned around `origin` (the Torso/HumanoidRootPart centre). The rig is
/// never simulated - it is a valid character tree, not a physics assembly.
fn build_character(player: &Instance, origin: DomVector3) -> Instance {
    let model = Instance::new_in_dom(player.dom_id, MODEL_CLASS);
    model.set_name(player.get_name());

    let root = character_part(
        &model,
        "HumanoidRootPart",
        DomVector3::new(2.0, 2.0, 1.0),
        origin,
    );
    root.set_property("Transparency", DomValue::Float32(1.0));
    root.set_property("CanCollide", DomValue::Bool(false));

    let torso = character_part(&model, "Torso", DomVector3::new(2.0, 2.0, 1.0), origin);
    let head = character_part(
        &model,
        "Head",
        DomVector3::new(2.0, 1.0, 1.0),
        offset_position(origin, 0.0, 1.5),
    );
    let left_arm = character_part(
        &model,
        "Left Arm",
        DomVector3::new(1.0, 2.0, 1.0),
        offset_position(origin, -1.5, 0.0),
    );
    let right_arm = character_part(
        &model,
        "Right Arm",
        DomVector3::new(1.0, 2.0, 1.0),
        offset_position(origin, 1.5, 0.0),
    );
    let left_leg = character_part(
        &model,
        "Left Leg",
        DomVector3::new(1.0, 2.0, 1.0),
        offset_position(origin, -0.5, -2.0),
    );
    let right_leg = character_part(
        &model,
        "Right Leg",
        DomVector3::new(1.0, 2.0, 1.0),
        offset_position(origin, 0.5, -2.0),
    );

    // Classic R6 palette; applying a HumanoidDescription recolours these.
    let yellow = DomColor3::new(0.96, 0.8, 0.19);
    let blue = DomColor3::new(0.05, 0.41, 0.67);
    let green = DomColor3::new(0.22, 0.55, 0.21);
    set_part_color(&head, yellow);
    set_part_color(&left_arm, yellow);
    set_part_color(&right_arm, yellow);
    set_part_color(&torso, blue);
    set_part_color(&left_leg, green);
    set_part_color(&right_leg, green);

    let humanoid = Instance::new_in_dom(model.dom_id, HUMANOID_CLASS);
    humanoid.set_parent(Some(model));
    humanoid.set_property("RootPart", DomValue::Ref(root.dom_ref));
    let animator = Instance::new_in_dom(model.dom_id, ANIMATOR_CLASS);
    animator.set_parent(Some(humanoid));

    model.set_property("PrimaryPart", DomValue::Ref(root.dom_ref));
    model
}

fn load_character(lua: &Lua, player: &Instance) -> LuaResult<()> {
    let state = state_of(lua, player)?;
    let token = state.get::<u64>("respawn_token").unwrap_or(0) + 1;
    state.set("respawn_token", token)?;
    state.set("respawn_pending", LuaValue::Nil)?;

    // The engine replaces the old character. Clearing the ref first keeps the
    // dying old Humanoid from finding this Player while it is destroyed.
    if let Some(mut old_character) = read_ref(player, "Character") {
        player.remove_property("Character");
        if !old_character.is_destroyed() {
            defer_signal(
                lua,
                *player,
                "event:CharacterRemoving",
                &[instance_to_lua(lua, old_character)?],
            )?;
            old_character.destroy();
        }
    }

    let character = build_character(player, spawn_position(player));
    if let Some(workspace) = workspace_of(player) {
        character.set_parent(Some(workspace));
    }
    player.set_property("Character", DomValue::Ref(character.dom_ref));
    defer_property_changed(lua, *player, "Character")?;

    let character_value = instance_to_lua(lua, character)?;
    defer_signal(
        lua,
        *player,
        "event:CharacterAdded",
        std::slice::from_ref(&character_value),
    )?;
    defer_signal(
        lua,
        *player,
        "event:CharacterAppearanceLoaded",
        &[character_value],
    )?;
    Ok(())
}

fn player_load_character(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    load_character(lua, this)
}

/// Returns one static Mouse per Player. There is no input backend, so the
/// pointer fields stay at their defaults (X/Y/ViewSizeX/ViewSizeY are 0) and
/// Target keeps the database's nil default.
fn player_get_mouse(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<LuaValue> {
    let state = state_of(lua, this)?;
    let cached = state.get::<LuaValue>("mouse")?;
    if let LuaValue::UserData(ud) = &cached {
        let alive = ud
            .borrow::<Instance>()
            .map(|mouse| !mouse.is_destroyed())
            .unwrap_or(false);
        if alive {
            return Ok(cached);
        }
    }
    let mouse = Instance::new_in_dom(this.dom_id, MOUSE_CLASS);
    let value = instance_to_lua(lua, mouse)?;
    state.set("mouse", value.clone())?;
    Ok(value)
}

/// The Player whose `Character` is a Model ancestor of this Humanoid.
fn owning_player(humanoid: &Instance) -> Option<Instance> {
    let players = find_service(humanoid, PLAYERS_CLASS)?;
    let mut current = humanoid.get_parent();
    while let Some(inst) = current {
        if inst.is_a(MODEL_CLASS) {
            let player = players.find_child(|child| {
                matches!(
                    child.properties.get(&ustr("Character")),
                    Some(DomValue::Ref(referent)) if *referent == inst.dom_ref
                )
            });
            if player.is_some() {
                return player;
            }
        }
        current = inst.get_parent();
    }
    None
}

/// Schedules the automatic respawn of a dead Player character. The timer is
/// a `task.delay`; when the task library is unavailable (a bare embedder) no
/// respawn happens. A token stored on the Player invalidates stale timers
/// whenever a character is loaded manually or by an earlier timer.
fn schedule_player_respawn(lua: &Lua, humanoid: &Instance) -> LuaResult<()> {
    let Some(player) = owning_player(humanoid) else {
        return Ok(());
    };
    let Some(players) = find_service(&player, PLAYERS_CLASS) else {
        return Ok(());
    };
    if !read_bool(&players, "CharacterAutoLoads").unwrap_or(true) {
        return Ok(());
    }
    let Some(delay) = task_function(lua, "delay") else {
        return Ok(());
    };
    let respawn_time = f64::from(read_f32(&players, "RespawnTime").unwrap_or(DEFAULT_RESPAWN_TIME));
    let state = state_of(lua, &player)?;
    let token = state.get::<u64>("respawn_token").unwrap_or(0);
    if state.get::<Option<u64>>("respawn_pending").unwrap_or(None) == Some(token) {
        return Ok(());
    }
    state.set("respawn_pending", token)?;
    let callback = lua.create_function(move |lua, ()| {
        if player.is_destroyed() {
            return Ok(());
        }
        let state = state_of(lua, &player)?;
        if state.get::<Option<u64>>("respawn_pending").unwrap_or(None) != Some(token) {
            return Ok(());
        }
        state.set("respawn_pending", LuaValue::Nil)?;
        load_character(lua, &player)?;
        Ok(())
    })?;
    delay.call::<()>((respawn_time, callback))?;
    Ok(())
}

/* ------------------------------------------------------------------ */
/* Sound                                                               */
/* ------------------------------------------------------------------ */

/*
    Sound playback without an audio backend. `Playing` is the real dom
    property; pause state and the last playback state live in the instance
    runtime state. Played / Stopped / Paused / Resumed fire synchronously from
    the matching method through the normal signal path (so they follow
    Workspace.SignalBehavior like every other event). There is no audio clock:
    `TimePosition` stays at 0 and `Ended` never fires because playback cannot
    finish - Stop reports `Stopped`, not `Ended`, exactly like the engine.
*/

fn sound_playing(inst: &Instance) -> bool {
    read_bool(inst, "Playing").unwrap_or(false)
}

fn sound_paused(lua: &Lua, inst: &Instance) -> LuaResult<bool> {
    Ok(state_of(lua, inst)?
        .get::<bool>("sound_paused")
        .unwrap_or(false))
}

fn set_sound_paused(lua: &Lua, inst: &Instance, paused: bool) -> LuaResult<()> {
    state_of(lua, inst)?.set("sound_paused", paused)
}

fn set_sound_state(lua: &Lua, inst: &Instance, state: &str) -> LuaResult<()> {
    state_of(lua, inst)?.set("sound_state", state)
}

/// Writes the Playing dom property and raises its Changed signals, so the
/// property and the playback methods always agree.
fn set_sound_playing(lua: &Lua, inst: &Instance, playing: bool) -> LuaResult<()> {
    if read_bool(inst, "Playing") == Some(playing) {
        return Ok(());
    }
    inst.set_property("Playing", DomValue::Bool(playing));
    signals::fire_property_changed(lua, *inst, "Playing");
    Ok(())
}

fn sound_play(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    if sound_playing(this) && !sound_paused(lua, this)? {
        return Ok(());
    }
    set_sound_paused(lua, this, false)?;
    set_sound_state(lua, this, "Playing")?;
    set_sound_playing(lua, this, true)?;
    signals::fire(lua, *this, "event:Played", &[]);
    Ok(())
}

fn sound_stop(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    let paused = sound_paused(lua, this)?;
    if !sound_playing(this) && !paused {
        return Ok(());
    }
    set_sound_paused(lua, this, false)?;
    set_sound_state(lua, this, "Cancelled")?;
    set_sound_playing(lua, this, false)?;
    // Stopping rewinds, like the engine.
    if read_f32(this, "TimePosition").unwrap_or(0.0) != 0.0 {
        this.set_property("TimePosition", DomValue::Float32(0.0));
        signals::fire_property_changed(lua, *this, "TimePosition");
    }
    signals::fire(lua, *this, "event:Stopped", &[]);
    Ok(())
}

fn sound_pause(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    if sound_paused(lua, this)? || !sound_playing(this) {
        return Ok(());
    }
    set_sound_paused(lua, this, true)?;
    set_sound_state(lua, this, "Paused")?;
    set_sound_playing(lua, this, false)?;
    signals::fire(lua, *this, "event:Paused", &[]);
    Ok(())
}

fn sound_resume(lua: &Lua, this: &Instance, _args: LuaMultiValue) -> LuaResult<()> {
    if !sound_paused(lua, this)? {
        return Ok(());
    }
    set_sound_paused(lua, this, false)?;
    set_sound_state(lua, this, "Playing")?;
    set_sound_playing(lua, this, true)?;
    signals::fire(lua, *this, "event:Resumed", &[]);
    Ok(())
}

fn sound_is_playing(lua: &Lua, this: &Instance) -> LuaResult<bool> {
    Ok(sound_playing(this) && !sound_paused(lua, this)?)
}

fn sound_playback_state(lua: &Lua, this: &Instance) -> LuaResult<EnumItem> {
    let name = if sound_paused(lua, this)? {
        "Paused".to_string()
    } else if sound_playing(this) {
        "Playing".to_string()
    } else {
        let last = state_of(lua, this)?
            .get::<String>("sound_state")
            .unwrap_or_else(|_| "Begin".to_string());
        // A direct write to Playing=false leaves the last method state
        // behind; report the idle start state instead of a stale "Playing".
        if last == "Playing" || last == "Paused" {
            "Begin".to_string()
        } else {
            last
        }
    };
    EnumItem::from_enum_name_and_name(PLAYBACK_STATE_ENUM, &name).ok_or_else(|| {
        LuaError::RuntimeError(format!("Enum.{PLAYBACK_STATE_ENUM}.{name} is missing"))
    })
}

/* ------------------------------------------------------------------ */
/* Registration                                                        */
/* ------------------------------------------------------------------ */

fn add_event_getter<F: LuaUserDataFields<Instance>>(
    fields: &mut F,
    class_name: &'static str,
    event_name: &'static str,
) {
    fields.add_field_method_get(event_name, move |lua, this: &Instance| {
        if !this.is_a(class_name) {
            return Err(LuaError::RuntimeError(format!(
                "{event_name} is not a valid member of {}",
                instance_error_display(this)
            )));
        }
        signals::get_signal(lua, *this, &format!("event:{event_name}"), event_name)
    });
}

/// Field getter for a class-specific member that other classes may also have:
/// outside the specialised class the generic property path is preserved
/// exactly (including its "not a valid member" errors).
fn add_field_with_fallback<F, G>(
    fields: &mut F,
    class_name: &'static str,
    field_name: &'static str,
    getter: G,
) where
    F: LuaUserDataFields<Instance>,
    G: 'static + Fn(&Lua, &Instance) -> LuaResult<LuaValue>,
{
    fields.add_field_method_get(field_name, move |lua, this: &Instance| {
        ensure_not_destroyed(this)?;
        if this.is_a(class_name) {
            getter(lua, this)
        } else {
            generic_property_get(lua, this, field_name)
        }
    });
}

fn add_animation_method<M, R, F>(methods: &mut M, method_name: &'static str, method: F)
where
    M: LuaUserDataMethods<Instance>,
    R: IntoLuaMulti,
    F: 'static + Fn(&Lua, &Instance, LuaMultiValue) -> LuaResult<R>,
{
    methods.add_method(method_name, move |lua, this, args: LuaMultiValue| {
        if this.is_destroyed() {
            return Err(LuaError::RuntimeError(
                "Instance has been destroyed".to_string(),
            ));
        }
        if this.is_a(HUMANOID_CLASS)
            || this.is_a(ANIMATOR_CLASS)
            || this.is_a(ANIMATION_CONTROLLER_CLASS)
        {
            method(lua, this, args)
        } else {
            Err(LuaError::RuntimeError(format!(
                "{method_name} is not a valid member of {}",
                instance_error_display(this)
            )))
        }
    });
}

/// Property read/write for a destroyed instance reached through one of the
/// direct field bindings below. Those bindings shadow the generic property
/// path, so a destroyed instance is handed back to the destroyed path here:
/// snapshot value or reflection default for its own class, plus the destroyed
/// overrides in `instance/base.rs` for Animator and the description colours.
fn destroyed_field_get(lua: &Lua, this: &Instance, name: &str) -> LuaResult<LuaValue> {
    let userdata = snapshot_userdata(lua, this)?;
    base::destroyed_property_get(lua, *this, &userdata, name)
}

fn destroyed_field_set(lua: &Lua, this: &Instance, name: &str, value: LuaValue) -> LuaResult<()> {
    let userdata = snapshot_userdata(lua, this)?;
    base::destroyed_property_set(lua, *this, &userdata, name, value)
}

fn describe_color(lua: &Lua, this: &Instance, name: &str) -> LuaResult<LuaValue> {
    let color = match this.get_property(name) {
        Some(DomValue::Color3(color)) => color,
        _ => DEFAULT_BODY_COLOR,
    };
    LuaValue::dom_value_to_lua(lua, &DomValue::Color3(color)).map_err(LuaError::from)
}

fn set_describe_color(lua: &Lua, this: &Instance, name: &str, value: LuaValue) -> LuaResult<()> {
    let color = match value.lua_to_dom_value(lua, Some(DomType::Color3)) {
        Ok(DomValue::Color3(color)) => color,
        Ok(_) => return Err(LuaError::RuntimeError("expected Color3".to_string())),
        Err(error) => return Err(error.into()),
    };
    if matches!(this.get_property(name), Some(DomValue::Color3(existing)) if existing == color) {
        return Ok(());
    }
    this.set_property(name, DomValue::Color3(color));
    defer_property_changed(lua, *this, name)
}

fn describe_scale(_lua: &Lua, this: &Instance, name: &str, fallback: f32) -> LuaResult<LuaValue> {
    let value = read_f32(this, name).unwrap_or(fallback);
    Ok(LuaValue::Number(f64::from(value)))
}

fn set_describe_scale(lua: &Lua, this: &Instance, name: &str, value: LuaValue) -> LuaResult<()> {
    let number = number_arg(lua, value)? as f32;
    // The avatar editor exposes scales in 0..1; applied values outside the
    // range are clamped by the engine.
    write_f32(lua, *this, name, number.clamp(0.0, 1.0))?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
pub fn add_fields<F: LuaUserDataFields<Instance>>(fields: &mut F) {
    // Humanoid: properties whose defaults or setters differ from the database.
    add_class_restricted_getter(fields, HUMANOID_CLASS, "Health", |_lua, this| {
        Ok(LuaValue::Number(f64::from(health_of(this))))
    });
    add_class_restricted_setter(fields, HUMANOID_CLASS, "Health", |lua, this, value: LuaValue| {
        let amount = number_arg(lua, value)?;
        set_health(lua, this, amount)
    });
    add_class_restricted_getter(fields, HUMANOID_CLASS, "MaxHealth", |_lua, this| {
        Ok(LuaValue::Number(f64::from(max_health_of(this))))
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "MaxHealth",
        |lua, this, value: LuaValue| {
            let amount = number_arg(lua, value)?;
            set_max_health(lua, this, amount)
        },
    );
    // Deprecated alias: the reflection database marks `maxHealth` as an alias
    // of `MaxHealth`, and mlua resolves registered fields before the generic
    // __index, so the alias needs its own entry to reach this getter.
    add_class_restricted_getter(fields, HUMANOID_CLASS, "maxHealth", |_lua, this| {
        Ok(LuaValue::Number(f64::from(max_health_of(this))))
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "maxHealth",
        |lua, this, value: LuaValue| {
            let amount = number_arg(lua, value)?;
            set_max_health(lua, this, amount)
        },
    );
    add_class_restricted_getter(fields, HUMANOID_CLASS, "WalkSpeed", |_lua, this| {
        Ok(LuaValue::Number(f64::from(walk_speed_of(this))))
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "WalkSpeed",
        |lua, this, value: LuaValue| {
            let amount = number_arg(lua, value)?;
            set_walk_speed(lua, this, amount)
        },
    );
    add_class_restricted_getter(fields, HUMANOID_CLASS, "JumpPower", |_lua, this| {
        Ok(LuaValue::Number(f64::from(jump_power_of(this))))
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "JumpPower",
        |lua, this, value: LuaValue| {
            let amount = number_arg(lua, value)?;
            set_jump_power(lua, this, amount)
        },
    );
    add_class_restricted_getter(fields, HUMANOID_CLASS, "JumpHeight", |_lua, this| {
        Ok(LuaValue::Number(f64::from(jump_height_of(this))))
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "JumpHeight",
        |lua, this, value: LuaValue| {
            let amount = number_arg(lua, value)?;
            set_jump_height(lua, this, amount)
        },
    );
    add_class_restricted_getter(fields, HUMANOID_CLASS, "HipHeight", |_lua, this| {
        Ok(LuaValue::Number(f64::from(hip_height_of(this))))
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "HipHeight",
        |lua, this, value: LuaValue| {
            let amount = number_arg(lua, value)?;
            write_f32(lua, *this, "HipHeight", amount as f32)?;
            Ok(())
        },
    );
    add_class_restricted_getter(fields, HUMANOID_CLASS, "MoveDirection", |lua, this| {
        let value = move_direction_of(this);
        LuaValue::dom_value_to_lua(lua, &DomValue::Vector3(value)).map_err(LuaError::from)
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "MoveDirection",
        |_lua, _this, _value: LuaValue| {
            Err(LuaError::RuntimeError(
                "Failed to set MoveDirection - property is read-only".to_string(),
            ))
        },
    );
    add_class_restricted_getter(fields, HUMANOID_CLASS, "WalkToPoint", |lua, this| {
        let value = match this.get_property("WalkToPoint") {
            Some(DomValue::Vector3(value)) => value,
            _ => DomVector3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
        };
        LuaValue::dom_value_to_lua(lua, &DomValue::Vector3(value)).map_err(LuaError::from)
    });
    // RootPart resolves through the character tree (see `root_part_of`); it is
    // assigned by the engine, never by scripts.
    add_class_restricted_getter(fields, HUMANOID_CLASS, "RootPart", |lua, this| {
        opt_instance_to_lua(lua, root_part_of(this))
    });
    add_class_restricted_setter(
        fields,
        HUMANOID_CLASS,
        "RootPart",
        |_lua, _this, _value: LuaValue| {
            Err(LuaError::RuntimeError(
                "Unable to assign property RootPart. Property is read only".to_string(),
            ))
        },
    );

    // Humanoid events that the signal table does not know about.
    add_event_getter(fields, HUMANOID_CLASS, "Died");
    add_event_getter(fields, HUMANOID_CLASS, "HealthChanged");
    add_event_getter(fields, HUMANOID_CLASS, "StateChanged");
    add_event_getter(fields, HUMANOID_CLASS, "StateEnabledChanged");
    add_event_getter(fields, HUMANOID_CLASS, "MoveToFinished");

    // State is not in the bundled reflection database. Other classes own a
    // State property, so the field falls back to the generic path for them.
    fields.add_field_method_get("State", |lua, this: &Instance| {
        if this.is_destroyed() {
            // The runtime state table outlives Destroy, so a destroyed Humanoid
            // still reports its last state (None if it never entered one);
            // every other class falls back to the destroyed property path.
            if this.is_a(HUMANOID_CLASS) {
                return enum_item_to_lua(lua, state_item(lua, this)?);
            }
            return destroyed_field_get(lua, this, "State");
        }
        if this.is_a(HUMANOID_CLASS) {
            enum_item_to_lua(lua, state_item(lua, this)?)
        } else {
            generic_property_get(lua, this, "State")
        }
    });
    fields.add_field_method_set("State", |lua, this: &mut Instance, value| {
        if this.is_destroyed() {
            if this.is_a(HUMANOID_CLASS) {
                return Err(LuaError::RuntimeError(
                    "Failed to set State - property is read-only".to_string(),
                ));
            }
            return destroyed_field_set(lua, this, "State", value);
        }
        if this.is_a(HUMANOID_CLASS) {
            Err(LuaError::RuntimeError(
                "Failed to set State - property is read-only".to_string(),
            ))
        } else {
            generic_property_set(lua, this, "State", value)
        }
    });

    // HumanoidDescription: colour defaults and scale clamps. Same fallback for
    // the classes that also own these property names.
    for name in [
        "HeadColor",
        "TorsoColor",
        "LeftArmColor",
        "RightArmColor",
        "LeftLegColor",
        "RightLegColor",
    ] {
        let getter_name = name;
        fields.add_field_method_get(name, move |lua, this: &Instance| {
            if this.is_destroyed() {
                return destroyed_field_get(lua, this, getter_name);
            }
            if this.is_a(DESCRIPTION_CLASS) {
                describe_color(lua, this, getter_name)
            } else {
                generic_property_get(lua, this, getter_name)
            }
        });
        let setter_name = name;
        fields.add_field_method_set(name, move |lua, this: &mut Instance, value| {
            if this.is_destroyed() {
                return destroyed_field_set(lua, this, setter_name, value);
            }
            if this.is_a(DESCRIPTION_CLASS) {
                set_describe_color(lua, this, setter_name, value)
            } else {
                generic_property_set(lua, this, setter_name, value)
            }
        });
    }

    // Scale defaults come from the bundled database; only the clamps are added.
    for (name, fallback) in [
        ("HeightScale", 1.0_f32),
        ("WidthScale", 1.0),
        ("DepthScale", 1.0),
        ("HeadScale", 1.0),
        ("BodyTypeScale", 0.3),
        ("ProportionScale", 1.0),
    ] {
        let getter_name = name;
        fields.add_field_method_get(name, move |lua, this: &Instance| {
            if this.is_destroyed() {
                return destroyed_field_get(lua, this, getter_name);
            }
            if this.is_a(DESCRIPTION_CLASS) {
                describe_scale(lua, this, getter_name, fallback)
            } else {
                generic_property_get(lua, this, getter_name)
            }
        });
        let setter_name = name;
        fields.add_field_method_set(name, move |lua, this: &mut Instance, value| {
            if this.is_destroyed() {
                return destroyed_field_set(lua, this, setter_name, value);
            }
            if this.is_a(DESCRIPTION_CLASS) {
                set_describe_scale(lua, this, setter_name, value)
            } else {
                generic_property_set(lua, this, setter_name, value)
            }
        });
    }

    add_event_getter(fields, DESCRIPTION_CLASS, "EmotesChanged");
    add_event_getter(fields, DESCRIPTION_CLASS, "EquippedEmotesChanged");

    // Animator is a Humanoid/AnimationController property backed by an
    // Animator child; every other class keeps the generic path.
    fields.add_field_method_get("Animator", |lua, this: &Instance| {
        if this.is_destroyed() {
            // Destroy removed the Animator child with the rest of the tree;
            // only an explicitly stored reference survives in the snapshot.
            return destroyed_field_get(lua, this, "Animator");
        }
        if this.is_a(HUMANOID_CLASS) || this.is_a(ANIMATION_CONTROLLER_CLASS) {
            instance_to_lua(lua, find_or_create_animator(this))
        } else {
            generic_property_get(lua, this, "Animator")
        }
    });

    // Players / Player simulation.
    add_class_restricted_getter(fields, PLAYERS_CLASS, "LocalPlayer", players_local_player);
    add_class_restricted_setter(fields, PLAYERS_CLASS, "LocalPlayer", players_set_local_player);
    add_event_getter(fields, PLAYERS_CLASS, "PlayerAdded");
    add_field_with_fallback(fields, PLAYERS_CLASS, "NumPlayers", |_lua, this| {
        let count = this
            .get_children()
            .into_iter()
            .filter(|child| child.is_a(PLAYER_CLASS))
            .count();
        Ok(LuaValue::Integer(count as i64))
    });
    add_event_getter(fields, PLAYER_CLASS, "CharacterAdded");
    add_event_getter(fields, PLAYER_CLASS, "CharacterRemoving");
    add_event_getter(fields, PLAYER_CLASS, "CharacterAppearanceLoaded");

    // Mouse is a static object (no input backend): the pointer fields are 0.
    for name in ["X", "Y", "ViewSizeX", "ViewSizeY"] {
        add_field_with_fallback(fields, MOUSE_CLASS, name, |_lua, _this| {
            Ok(LuaValue::Number(0.0))
        });
    }

    // Sound playback: Playing is a dom property, pause state is runtime.
    add_event_getter(fields, SOUND_CLASS, "Played");
    add_event_getter(fields, SOUND_CLASS, "Stopped");
    add_event_getter(fields, SOUND_CLASS, "Paused");
    add_event_getter(fields, SOUND_CLASS, "Resumed");
    add_event_getter(fields, SOUND_CLASS, "Ended");
    add_field_with_fallback(fields, SOUND_CLASS, "IsPlaying", |lua, this| {
        Ok(LuaValue::Boolean(sound_is_playing(lua, this)?))
    });
    add_field_with_fallback(fields, SOUND_CLASS, "IsPaused", |lua, this| {
        Ok(LuaValue::Boolean(sound_paused(lua, this)?))
    });
    add_field_with_fallback(fields, SOUND_CLASS, "PlaybackState", |lua, this| {
        enum_item_to_lua(lua, sound_playback_state(lua, this)?)
    });

    // BindableFunction.OnInvoke lives in signals.rs; this module is the one
    // class module wired into the Instance userdata.
    signals::add_bindable_fields(fields);
}

pub fn add_methods<M: LuaUserDataMethods<Instance>>(methods: &mut M) {
    add_class_restricted_method(methods, HUMANOID_CLASS, "MoveTo", humanoid_move_to);
    add_class_restricted_method(methods, HUMANOID_CLASS, "moveTo", humanoid_move_to);
    add_class_restricted_method(methods, HUMANOID_CLASS, "TakeDamage", humanoid_take_damage);
    add_class_restricted_method(methods, HUMANOID_CLASS, "takeDamage", humanoid_take_damage);
    add_class_restricted_method(methods, HUMANOID_CLASS, "damage", humanoid_take_damage);
    add_class_restricted_method(methods, HUMANOID_CLASS, "ChangeState", humanoid_change_state);
    add_class_restricted_method(methods, HUMANOID_CLASS, "GetState", humanoid_get_state);
    add_class_restricted_method(
        methods,
        HUMANOID_CLASS,
        "GetStateEnabled",
        humanoid_get_state_enabled,
    );
    add_class_restricted_method(
        methods,
        HUMANOID_CLASS,
        "SetStateEnabled",
        humanoid_set_state_enabled,
    );
    add_class_restricted_method(methods, HUMANOID_CLASS, "EquipTool", humanoid_equip_tool);
    add_class_restricted_method(methods, HUMANOID_CLASS, "PlayEmoteAsync", humanoid_play_emote);
    add_class_restricted_method(
        methods,
        HUMANOID_CLASS,
        "ApplyDescription",
        humanoid_apply_description,
    );
    add_class_restricted_method(
        methods,
        HUMANOID_CLASS,
        "ApplyDescriptionAsync",
        humanoid_apply_description,
    );
    add_class_restricted_method(
        methods,
        HUMANOID_CLASS,
        "GetAppliedDescription",
        humanoid_get_applied_description,
    );

    add_animation_method(methods, "LoadAnimation", animation_load);
    add_animation_method(methods, "loadAnimation", animation_load);
    add_animation_method(methods, "GetPlayingAnimationTracks", playing_tracks);

    // Players / Player simulation.
    add_class_restricted_method(
        methods,
        PLAYERS_CLASS,
        "CreateLocalPlayer",
        players_create_local_player,
    );
    add_class_restricted_method(methods, PLAYERS_CLASS, "GetPlayers", players_get_players);
    add_class_restricted_method(
        methods,
        PLAYERS_CLASS,
        "GetPlayerFromCharacter",
        players_get_player_from_character,
    );
    add_class_restricted_method(
        methods,
        PLAYERS_CLASS,
        "GetPlayerByUserId",
        players_get_player_by_user_id,
    );
    add_class_restricted_method(methods, PLAYER_CLASS, "LoadCharacter", player_load_character);
    add_class_restricted_method(methods, PLAYER_CLASS, "GetMouse", player_get_mouse);

    // Sound playback.
    add_class_restricted_method(methods, SOUND_CLASS, "Play", sound_play);
    add_class_restricted_method(methods, SOUND_CLASS, "Stop", sound_stop);
    add_class_restricted_method(methods, SOUND_CLASS, "Pause", sound_pause);
    add_class_restricted_method(methods, SOUND_CLASS, "Resume", sound_resume);

    // BindableEvent:Fire / BindableFunction:Invoke (see signals.rs).
    signals::add_bindable_methods(methods);

    add_class_restricted_method(methods, DESCRIPTION_CLASS, "AddEmote", description_add_emote);
    add_class_restricted_method(
        methods,
        DESCRIPTION_CLASS,
        "RemoveEmote",
        description_remove_emote,
    );
    add_class_restricted_method(methods, DESCRIPTION_CLASS, "GetEmotes", description_get_emotes);
    add_class_restricted_method(methods, DESCRIPTION_CLASS, "SetEmotes", description_set_emotes);
    add_class_restricted_method(
        methods,
        DESCRIPTION_CLASS,
        "GetEquippedEmotes",
        description_get_equipped_emotes,
    );
    add_class_restricted_method(
        methods,
        DESCRIPTION_CLASS,
        "SetEquippedEmotes",
        description_set_equipped_emotes,
    );
}
