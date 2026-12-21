#![allow(clippy::items_after_statements)]

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, RwLock},
};

use mlua::prelude::*;

use glam::{EulerRot, Mat3, Mat4, Vec3};
use rbx_dom_weak::{
    Instance as DomInstance,
    types::{Ref as DomRef, Variant as DomValue, VariantType as DomType, Vector3 as DomVector3},
};
use rbx_reflection::{PropertyTag, Scriptability};

use crate::{
    datatypes::{
        attributes::{ensure_valid_attribute_name, ensure_valid_attribute_value},
        conversion::{DomValueToLua, LuaToDomValue},
        extension::DomValueExt,
        types::{
            BrickColor, CFrame, Color3, EnumItem, UDim2, Vector2, Vector3, enum_item_to_lua,
        },
        userdata_impl_eq, userdata_impl_to_string,
    },
    shared::{
        classes::add_class_restricted_method,
        instance::{class_is_a, class_is_a_service, class_name_chain, find_property_info},
    },
};

use super::{
    Instance, collection_service, data_model, instance_to_lua, instances_to_lua, migration,
    opt_instance_to_lua, registry::InstanceRegistry, rekey_cache_after_transfer, signals,
};

#[allow(clippy::too_many_lines)]
pub fn add_methods<M: LuaUserDataMethods<Instance>>(m: &mut M) {
    m.add_meta_method(LuaMetaMethod::ToString, |lua, this, ()| {
        ensure_not_destroyed(this)?;
        userdata_impl_to_string(lua, this, ())
    });
    m.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
    // NOTE: Index / NewIndex are registered as meta *functions* (not methods)
    // so we can copy the (Copy) Instance out and immediately drop the borrow on
    // the userdata. That lets us hand the *canonical* userdata to user-registered
    // property getters/setters - preserving instance identity - without risking a
    // re-borrow error if their callback calls a method on the passed instance.
    m.add_meta_function(
        LuaMetaMethod::Index,
        |lua, (this, prop_name): (LuaAnyUserData, LuaString)| {
            let inst = *this.borrow::<Instance>()?;
            // Borrowing the Lua string avoids copying the property name on
            // every access; it stays valid for the whole call.
            let prop_name = prop_name.to_str()?;
            instance_property_get(lua, inst, &this, prop_name.as_ref())
        },
    );
    m.add_meta_function(
        LuaMetaMethod::NewIndex,
        |lua, (this, prop_name, prop_value): (LuaAnyUserData, LuaString, LuaValue)| {
            let inst = *this.borrow::<Instance>()?;
            let prop_name = prop_name.to_str()?;
            instance_property_set(lua, inst, &this, prop_name.as_ref(), prop_value)
        },
    );
    m.add_method("Clone", clone_method);
    m.add_method("clone", clone_method);
    // Destroy / ClearAllChildren are registered as plain functions over the
    // userdata (like Index/NewIndex above) so the Instance borrow is dropped
    // before any signal handlers run - handlers may freely mutate instances.
    m.add_function("Destroy", |lua, args| destroy_function(lua, args));
    m.add_function("destroy", |lua, args| destroy_function(lua, args));
    m.add_function("ClearAllChildren", |lua, args| clear_children_function(lua, args));
    m.add_method("GetChildren", get_children_method);
    m.add_method("children", get_children_method);
    m.add_method("getChildren", get_children_method);
    m.add_method("GetDescendants", |lua, this, ()| {
        ensure_not_destroyed(this)?;
        instances_to_lua(lua, this.get_descendants_preorder())
    });
    m.add_method("QueryDescendants", |lua, this, selector: String| {
        ensure_not_destroyed(this)?;
        let matches =
            super::query::query_descendants(*this, &selector).map_err(LuaError::runtime)?;
        instances_to_lua(lua, matches)
    });
    m.add_method("GetFullName", |lua, this, ()| {
        // A destroyed instance keeps its own name and has lost its ancestry,
        // so the engine returns just the name instead of erroring.
        if this.is_destroyed() {
            return destroyed_name(lua, *this).into_lua(lua);
        }
        // GetFullName stops at the DataModel, but the DataModel itself still
        // answers its own name - "Game" - rather than an empty string.
        if this.get_class_name() == data_model::CLASS_NAME {
            return effective_instance_name(this).into_lua(lua);
        }
        this.get_full_name().into_lua(lua)
    });
    m.add_method("GetDebugId", |lua, this, ()| {
        this.dom_ref.to_string().into_lua(lua)
    });
    m.add_method("FindFirstAncestor", find_first_ancestor);
    m.add_method("FindFirstAncestorOfClass", find_first_ancestor_of_class);
    m.add_method("FindFirstAncestorWhichIsA", find_first_ancestor_which_is_a);
    m.add_method("FindFirstChild", find_first_child);
    m.add_method("findFirstChild", find_first_child);
    m.add_method("FindFirstChildOfClass", find_first_child_of_class);
    m.add_method("FindFirstChildWhichIsA", find_first_child_which_is_a);
    m.add_method("IsA", is_a_method);
    m.add_method("Remove", remove_method);
    m.add_method("WaitForChild", wait_for_child);
    m.add_method("FindFirstDescendant", find_first_descendant);
    m.add_method(
        "IsAncestorOf",
        |_, this, instance: LuaUserDataRef<Instance>| {
            // Destroyed instances have no ancestry in either direction.
            if this.is_destroyed() || instance.is_destroyed() {
                return Ok(false);
            }
            // Referents collide across doms (issue #356), so an ancestor
            // match only counts within the same dom.
            if instance.dom_id != this.dom_id {
                return Ok(false);
            }
            Ok(instance
                .find_ancestor(|ancestor| ancestor.referent() == this.dom_ref)
                .is_some())
        },
    );
    m.add_method("IsDescendantOf", is_descendant_of_method);
    m.add_method("isDescendantOf", is_descendant_of_method);
    m.add_method("GetAttribute", |lua, this, name: String| {
        ensure_not_destroyed(this)?;
        match this.get_attribute(name) {
            // Instance-valued attributes must keep canonical identity, which
            // the generic dom conversion cannot provide (it resolves to nil).
            Some(DomValue::Ref(referent)) => {
                opt_instance_to_lua(lua, Instance::new_opt(this.dom_id, referent))
            }
            Some(attribute) => Ok(LuaValue::dom_value_to_lua(lua, &attribute)?),
            None => Ok(LuaValue::Nil),
        }
    });
    m.add_method("GetAttributes", |lua, this, ()| {
        ensure_not_destroyed(this)?;
        let attributes = this.get_attributes();
        let tab = lua.create_table_with_capacity(0, attributes.len())?;
        for (key, value) in attributes {
            match value {
                DomValue::Ref(referent) => {
                    tab.set(key, opt_instance_to_lua(lua, Instance::new_opt(this.dom_id, referent))?)?;
                }
                _ => {
                    tab.set(key, LuaValue::dom_value_to_lua(lua, &value)?)?;
                }
            }
        }
        Ok(tab)
    });
    m.add_method(
        "SetAttribute",
        |lua, this, (attribute_name, lua_value): (String, LuaValue)| {
            ensure_not_destroyed(this)?;
            ensure_valid_attribute_name(&attribute_name)?;
            if lua_value.is_nil() || lua_value.is_null() {
                if this.get_attribute(&attribute_name).is_some() {
                    this.remove_attribute(&attribute_name);
                    signals::fire(lua, *this, &format!("attr:{attribute_name}"), &[]);
                    signals::fire(
                        lua,
                        *this,
                        "event:AttributeChanged",
                        &[string_value(lua, &attribute_name)],
                    );
                }
                Ok(())
            } else {
                match lua_value.lua_to_dom_value(lua, None) {
                    Ok(dom_value) => {
                        // Instance references are valid attribute values in
                        // Roblox; all other types go through the shared
                        // attribute-type validation.
                        if !matches!(dom_value, DomValue::Ref(_)) {
                            ensure_valid_attribute_value(&dom_value)?;
                        }
                        // Mirror set_attribute's int->float normalization so
                        // the same-value check below compares like with like.
                        let normalized = match &dom_value {
                            DomValue::Int32(value) => DomValue::Float32(*value as f32),
                            DomValue::Int64(value) => DomValue::Float64(*value as f64),
                            value => value.clone(),
                        };
                        if this.get_attribute(&attribute_name) == Some(normalized) {
                            return Ok(());
                        }
                        this.set_attribute(&attribute_name, dom_value);
                        signals::fire(lua, *this, &format!("attr:{attribute_name}"), &[]);
                        signals::fire(
                            lua,
                            *this,
                            "event:AttributeChanged",
                            &[string_value(lua, &attribute_name)],
                        );
                        Ok(())
                    }
                    Err(e) => Err(e.into()),
                }
            }
        },
    );
    m.add_method("GetTags", |_, this, ()| {
        ensure_not_destroyed(this)?;
        Ok(this.get_tags())
    });
    m.add_method("HasTag", |_, this, tag: String| {
        ensure_not_destroyed(this)?;
        Ok(this.has_tag(tag))
    });
    m.add_method("AddTag", |lua, this, tag: String| {
        ensure_not_destroyed(this)?;
        collection_service::add_tagged(lua, this, &tag);
        Ok(())
    });
    m.add_method("RemoveTag", |lua, this, tag: String| {
        ensure_not_destroyed(this)?;
        collection_service::remove_tagged(lua, this, &tag);
        Ok(())
    });
    m.add_method("GetPropertyChangedSignal", |lua, this, args: LuaMultiValue| {
        ensure_not_destroyed(this)?;
        let values = args.into_vec();
        let prop_name = cast_string_arg(&multi_arg(&values, 0))?;
        if prop_name != "Name"
            && prop_name != "Parent"
            && find_property_info(this.class_name, &prop_name).is_none()
        {
            return Err(LuaError::RuntimeError(format!(
                "'{prop_name}' is not a valid property of {}",
                this.get_class_name()
            )));
        }
        signals::get_signal(lua, *this, &format!("prop:{prop_name}"), &prop_name)
    });
    m.add_method("GetAttributeChangedSignal", |lua, this, args: LuaMultiValue| {
        ensure_not_destroyed(this)?;
        let values = args.into_vec();
        let attribute_name = cast_string_arg(&multi_arg(&values, 0))?;
        signals::get_signal(
            lua,
            *this,
            &format!("attr:{attribute_name}"),
            "AttributeChanged",
        )
    });
    m.add_method("ResetPropertyToDefault", |lua, this, args: LuaMultiValue| {
        ensure_not_destroyed(this)?;
        let values = args.into_vec();
        let prop_name = cast_string_arg(&multi_arg(&values, 0))?;
        reset_property_to_default(lua, this, &prop_name)
    });
    // PVInstance / Model geometry. Class-restricted because the engine only
    // exposes each member below its owning class in the hierarchy.
    add_class_restricted_method(m, "PVInstance", "GetPivot", pv_instance_get_pivot);
    add_class_restricted_method(m, "PVInstance", "PivotTo", pv_instance_pivot_to_method);
    add_class_restricted_method(m, "Model", "GetBoundingBox", model_get_bounding_box);
    add_class_restricted_method(m, "Model", "GetExtentsSize", model_get_extents_size);
    add_class_restricted_method(m, "Model", "GetScale", model_get_scale);
    add_class_restricted_method(m, "Model", "ScaleTo", model_scale_to);
    add_class_restricted_method(m, "Model", "MoveTo", model_move_to);
    add_class_restricted_method(m, "Model", "TranslateBy", model_translate_by);
}

fn instance_value(lua: &Lua, inst: Instance) -> LuaValue {
    instance_to_lua(lua, inst).unwrap_or(LuaValue::Nil)
}

fn string_value(lua: &Lua, value: &str) -> LuaValue {
    lua.create_string(value)
        .map(LuaValue::String)
        .unwrap_or(LuaValue::Nil)
}

fn multi_arg(args: &[LuaValue], index: usize) -> LuaValue {
    args.get(index).cloned().unwrap_or(LuaValue::Nil)
}

// ---------------------------------------------------------------------------
// Class-specific property behaviour
//
// The generic reflection path serves whatever the bundled reflection database
// declares. These handlers fill in engine semantics it does not carry: derived
// properties (Position from CFrame), unit clamps, pivot and bounding box
// geometry, and the ValueBase Changed argument. Each entry is restricted to
// its class, so nothing is intercepted where the engine has no such member.
// ---------------------------------------------------------------------------

const DESTROYED_NAMES_REGISTRY_KEY: &str = "__sol_destroyed_instance_names";

fn instance_cache_key(inst: &Instance) -> String {
    format!("{}:{}", inst.dom_id, inst.dom_ref)
}

/// The name the engine reports for an instance.
///
/// The DataModel is the one instance whose creation default is not its class
/// name: the engine names it "Game" (`game.Name`, `game:GetFullName()`), while
/// a dom built by `Instance.new("DataModel")` carries "DataModel" until it is
/// renamed. Only that exact default is translated - an explicit rename wins.
fn effective_instance_name(inst: &Instance) -> String {
    let name = inst.get_name();
    if inst.get_class_name() == data_model::CLASS_NAME && name == data_model::CLASS_NAME {
        "Game".to_string()
    } else {
        name
    }
}

fn destroyed_name_cache(lua: &Lua) -> Option<LuaTable> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(DESTROYED_NAMES_REGISTRY_KEY) {
        return Some(table);
    }
    let table = lua.create_table().ok()?;
    lua.set_named_registry_value(DESTROYED_NAMES_REGISTRY_KEY, &table)
        .ok()?;
    Some(table)
}

fn remember_destroyed_name_value(lua: &Lua, inst: Instance, name: String) {
    if let Some(cache) = destroyed_name_cache(lua) {
        let _ = cache.set(instance_cache_key(&inst), name);
    }
}

fn destroyed_name(lua: &Lua, inst: Instance) -> String {
    destroyed_name_cache(lua)
        .and_then(|cache| cache.get::<String>(instance_cache_key(&inst)).ok())
        .unwrap_or_else(|| inst.get_class_name().to_string())
}

fn set_destroyed_name(lua: &Lua, inst: Instance, value: LuaValue) -> LuaResult<()> {
    let name = String::from_lua(value, lua)?;
    let Some(cache) = destroyed_name_cache(lua) else {
        return Ok(());
    };
    let changed = destroyed_name(lua, inst) != name;
    cache.set(instance_cache_key(&inst), name)?;
    if changed {
        signals::fire_property_changed(lua, inst, "Name");
    }
    Ok(())
}

// Effective value of a property: the stored value, or the reflection default.
fn dom_prop(inst: &Instance, name: &str) -> Option<DomValue> {
    inst.get_property(name).or_else(|| {
        find_property_info(inst.class_name, name).and_then(|info| info.value_default.cloned())
    })
}

fn dom_value_eq(current: Option<&DomValue>, new: &DomValue) -> bool {
    match (current, new) {
        // An unset Ref property reads as nil; the setter stores nil as
        // Ref::none() - both mean "no value".
        (None, DomValue::Ref(referent)) => referent.is_none(),
        (Some(current), new) => current == new,
        (None, _) => false,
    }
}

/// Whether `value` equals the effective current value of a property: the
/// stored one, or the reflection default - fetched lazily and compared by
/// reference, so a read never clones the default.
fn effective_value_eq(
    inst: &Instance,
    name: &str,
    value: &DomValue,
    default: impl FnOnce() -> Option<&'static DomValue>,
) -> bool {
    match inst.get_property(name) {
        Some(current) => &current == value,
        None => match default() {
            Some(default) => default == value,
            // An unset Ref property reads as nil; the setter stores nil as
            // Ref::none() - both mean "no value".
            None => matches!(value, DomValue::Ref(referent) if referent.is_none()),
        },
    }
}

fn store_property(lua: &Lua, inst: Instance, name: &str, value: DomValue) -> LuaResult<()> {
    if effective_value_eq(&inst, name, &value, || {
        find_property_info(inst.class_name, name).and_then(|info| info.value_default)
    }) {
        return Ok(());
    }
    inst.set_property(name, value);
    signals::fire_property_changed(lua, inst, name);
    Ok(())
}

fn fire_property_changed(lua: &Lua, inst: Instance, prop_name: &str, new_value: Option<&DomValue>) {
    signals::fire_property_signal(lua, inst, prop_name);
    // ValueBase overrides Changed to carry the new value (the dump declares a
    // per-class Changed signature); every other property carries its name.
    let argument = if prop_name == "Value" && class_is_a(inst.class_name, "ValueBase").unwrap_or(false)
    {
        match new_value {
            Some(DomValue::Ref(referent)) if referent.is_some() => {
                opt_instance_to_lua(lua, Instance::new_opt(inst.dom_id, *referent))
                    .unwrap_or(LuaValue::Nil)
            }
            Some(value) => LuaValue::dom_value_to_lua(lua, value).unwrap_or(LuaValue::Nil),
            None => LuaValue::Nil,
        }
    } else if let Ok(name) = lua.create_string(prop_name) {
        LuaValue::String(name)
    } else {
        LuaValue::Nil
    };
    signals::fire(lua, inst, "event:Changed", &[argument]);
}

fn lua_cframe(lua: &Lua, value: CFrame) -> LuaResult<LuaValue> {
    Ok(LuaValue::UserData(lua.create_userdata(value)?))
}

fn lua_vector3(lua: &Lua, value: Vector3) -> LuaResult<LuaValue> {
    Ok(LuaValue::UserData(lua.create_userdata(value)?))
}

fn dom_vector3(value: Vec3) -> DomVector3 {
    DomVector3::new(value.x, value.y, value.z)
}

fn rotation_of(cframe: &CFrame) -> Mat3 {
    Mat3::from_mat4(cframe.0)
}

fn part_cframe(inst: &Instance) -> CFrame {
    match dom_prop(inst, "CFrame") {
        Some(DomValue::CFrame(value)) => CFrame::from(value),
        _ => CFrame::IDENTITY,
    }
}

fn part_size(inst: &Instance) -> Vec3 {
    match dom_prop(inst, "Size") {
        Some(DomValue::Vector3(value)) => Vec3::new(value.x, value.y, value.z),
        _ => Vec3::ONE,
    }
}

fn vector3_of(inst: &Instance, name: &str) -> Vector3 {
    match dom_prop(inst, name) {
        Some(DomValue::Vector3(value)) => Vector3::from(value),
        _ => Vector3(Vec3::ZERO),
    }
}

fn pivot_offset(inst: &Instance) -> CFrame {
    match dom_prop(inst, "PivotOffset") {
        Some(DomValue::CFrame(value)) => CFrame::from(value),
        _ => CFrame::IDENTITY,
    }
}

fn primary_part(inst: &Instance) -> Option<Instance> {
    match inst.get_property("PrimaryPart") {
        Some(DomValue::Ref(referent)) if referent.is_some() => {
            Instance::new_opt(inst.dom_id, referent)
        }
        _ => None,
    }
}

/**
    Extracts (rx, ry, rz) in intrinsic XYZ order from a rotation matrix - the
    same extraction the `CFrame` datatype uses for `ToEulerAnglesXYZ`.
*/
fn euler_xyz_from_mat3(m: Mat3) -> (f32, f32, f32) {
    let ry = m.z_axis.x.clamp(-1.0, 1.0).asin();
    if m.z_axis.x.abs() < 1.0 {
        let rx = (-m.z_axis.y).atan2(m.z_axis.z);
        let rz = (-m.y_axis.x).atan2(m.x_axis.x);
        (rx, ry, rz)
    } else {
        let rx = m.y_axis.z.atan2(m.y_axis.y);
        (rx, ry, 0.0)
    }
}

fn extend_corners(min: &mut Vec3, max: &mut Vec3, cframe: &Mat4, half: Vec3) {
    for x in [-half.x, half.x] {
        for y in [-half.y, half.y] {
            for z in [-half.z, half.z] {
                let point = cframe.transform_point3(Vec3::new(x, y, z));
                *min = (*min).min(point);
                *max = (*max).max(point);
            }
        }
    }
}

// World AABB of one BasePart as (center, size).
fn part_bounds(inst: &Instance) -> (Vec3, Vec3) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    extend_corners(
        &mut min,
        &mut max,
        &part_cframe(inst).0,
        part_size(inst) * 0.5,
    );
    if min.is_finite() && max.is_finite() {
        ((min + max) * 0.5, max - min)
    } else {
        (Vec3::ZERO, Vec3::ZERO)
    }
}

// Bounds of every descendant BasePart, in the PrimaryPart's frame when one is
// set: (rotation, center, size).
fn model_bounds(inst: &Instance) -> (Mat3, Vec3, Vec3) {
    let rotation = primary_part(inst)
        .map(|primary| rotation_of(&part_cframe(&primary)))
        .unwrap_or(Mat3::IDENTITY);
    let inverse = Mat4::from_mat3(rotation.transpose());
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for node in inst.get_descendants_preorder() {
        if !class_is_a(node.class_name, "BasePart").unwrap_or(false) {
            continue;
        }
        let cframe = inverse * part_cframe(&node).0;
        extend_corners(&mut min, &mut max, &cframe, part_size(&node) * 0.5);
    }
    if min.is_finite() && max.is_finite() {
        (rotation, rotation * ((min + max) * 0.5), max - min)
    } else {
        (rotation, Vec3::ZERO, Vec3::ZERO)
    }
}

fn model_pivot(inst: &Instance) -> CFrame {
    if let Some(primary) = primary_part(inst) {
        return part_cframe(&primary) * pivot_offset(inst);
    }
    let has_parts = inst
        .get_descendants_preorder()
        .iter()
        .any(|node| class_is_a(node.class_name, "BasePart").unwrap_or(false));
    if has_parts {
        let (_, center, _) = model_bounds(inst);
        CFrame(Mat4::from_translation(center)) * pivot_offset(inst)
    } else {
        // With no geometry the pivot cannot be derived: the engine keeps the
        // last explicitly assigned WorldPivot instead.
        match dom_prop(inst, "WorldPivot") {
            Some(DomValue::CFrame(value)) => CFrame::from(value) * pivot_offset(inst),
            _ => pivot_offset(inst),
        }
    }
}

fn pv_instance_pivot(inst: &Instance) -> CFrame {
    if class_is_a(inst.class_name, "BasePart").unwrap_or(false) {
        part_cframe(inst) * pivot_offset(inst)
    } else {
        model_pivot(inst)
    }
}

fn pv_instance_pivot_to(lua: &Lua, inst: &Instance, target: CFrame) -> LuaResult<()> {
    if class_is_a(inst.class_name, "BasePart").unwrap_or(false) {
        let target = target * CFrame(pivot_offset(inst).0.inverse());
        return store_property(lua, *inst, "CFrame", DomValue::CFrame(target.into()));
    }
    let delta = target * CFrame(pv_instance_pivot(inst).0.inverse());
    for node in inst.get_descendants_preorder() {
        if !class_is_a(node.class_name, "BasePart").unwrap_or(false) {
            continue;
        }
        let cframe = delta * part_cframe(&node);
        store_property(lua, node, "CFrame", DomValue::CFrame(cframe.into()))?;
    }
    if class_is_a(inst.class_name, "Model").unwrap_or(false) {
        // Keeps the pivot of a geometry-less Model, which cannot be derived
        // from its (absent) parts.
        store_property(lua, *inst, "WorldPivot", DomValue::CFrame(target.into()))?;
    }
    Ok(())
}

fn pv_instance_get_pivot(lua: &Lua, inst: &Instance, (): ()) -> LuaResult<LuaValue> {
    lua_cframe(lua, pv_instance_pivot(inst))
}

fn pv_instance_pivot_to_method(
    lua: &Lua,
    inst: &Instance,
    target: LuaUserDataRef<CFrame>,
) -> LuaResult<()> {
    pv_instance_pivot_to(lua, inst, *target)
}

fn model_get_bounding_box(lua: &Lua, inst: &Instance, (): ()) -> LuaResult<(LuaValue, LuaValue)> {
    let (rotation, center, size) = model_bounds(inst);
    let cframe = CFrame(Mat4::from_cols(
        rotation.x_axis.extend(0.0),
        rotation.y_axis.extend(0.0),
        rotation.z_axis.extend(0.0),
        center.extend(1.0),
    ));
    Ok((lua_cframe(lua, cframe)?, lua_vector3(lua, Vector3(size))?))
}

fn model_get_extents_size(lua: &Lua, inst: &Instance, (): ()) -> LuaResult<LuaValue> {
    let (_, _, size) = model_bounds(inst);
    lua_vector3(lua, Vector3(size))
}

fn model_get_scale(_lua: &Lua, inst: &Instance, (): ()) -> LuaResult<f32> {
    match dom_prop(inst, "Scale") {
        Some(DomValue::Float32(scale)) => Ok(scale),
        Some(DomValue::Float64(scale)) => Ok(scale as f32),
        _ => Ok(1.0),
    }
}

fn model_scale_to(lua: &Lua, inst: &Instance, factor: f32) -> LuaResult<()> {
    let pivot = pv_instance_pivot(inst).0.w_axis.truncate();
    for node in inst.get_descendants_preorder() {
        if !class_is_a(node.class_name, "BasePart").unwrap_or(false) {
            continue;
        }
        let cframe = part_cframe(&node).0;
        let position = pivot + (cframe.w_axis.truncate() - pivot) * factor;
        let scaled = Mat4::from_cols(
            cframe.x_axis,
            cframe.y_axis,
            cframe.z_axis,
            position.extend(1.0),
        );
        store_property(lua, node, "CFrame", DomValue::CFrame(CFrame(scaled).into()))?;
        store_property(
            lua,
            node,
            "Size",
            DomValue::Vector3(dom_vector3(part_size(&node) * factor)),
        )?;
    }
    store_property(lua, *inst, "Scale", DomValue::Float32(factor))
}

fn model_move_to(lua: &Lua, inst: &Instance, position: LuaUserDataRef<Vector3>) -> LuaResult<()> {
    let pivot = pv_instance_pivot(inst);
    let rotation = Mat4::from_cols(
        pivot.0.x_axis,
        pivot.0.y_axis,
        pivot.0.z_axis,
        Vec3::ZERO.extend(1.0),
    );
    let target = CFrame(Mat4::from_translation((*position).0) * rotation);
    pv_instance_pivot_to(lua, inst, target)
}

fn model_translate_by(lua: &Lua, inst: &Instance, delta: LuaUserDataRef<Vector3>) -> LuaResult<()> {
    let mut target = pv_instance_pivot(inst);
    target.0.w_axis += (*delta).0.extend(0.0);
    pv_instance_pivot_to(lua, inst, target)
}

fn class_property_get(lua: &Lua, inst: &Instance, prop_name: &str) -> Option<LuaResult<LuaValue>> {
    // Dispatch on the property name first: the class checks are only paid for
    // the handful of derived properties, never for an ordinary dom property.
    match prop_name {
        "Position" | "Orientation" | "Rotation" | "ExtentsSize" | "ExtentsCFrame"
        | "AssemblyLinearVelocity" | "Velocity" | "AssemblyAngularVelocity" | "RotVelocity"
        | "CenterOfMass" | "AssemblyCenterOfMass" | "AssemblyRootPart" | "brickColor"
        | "LocalTransparencyModifier" => {
            if !class_is_a(inst.class_name, "BasePart").unwrap_or(false) {
                return None;
            }
        }
        "PivotOffset" => {
            if class_is_a(inst.class_name, "PVInstance").unwrap_or(false) {
                return Some(lua_cframe(lua, pivot_offset(inst)));
            }
            return None;
        }
        "WorldPivot" => {
            if class_is_a(inst.class_name, "Model").unwrap_or(false) {
                return Some(lua_cframe(lua, pv_instance_pivot(inst)));
            }
            return None;
        }
        _ => return None,
    }
    match prop_name {
        "Position" => {
            let position = part_cframe(inst).0.w_axis.truncate();
            Some(lua_vector3(lua, Vector3(position)))
        }
        "Orientation" | "Rotation" => {
            let (rx, ry, rz) = euler_xyz_from_mat3(rotation_of(&part_cframe(inst)));
            Some(lua_vector3(
                lua,
                Vector3(Vec3::new(
                    rx.to_degrees(),
                    ry.to_degrees(),
                    rz.to_degrees(),
                )),
            ))
        }
        "ExtentsSize" => {
            let (_, size) = part_bounds(inst);
            Some(lua_vector3(lua, Vector3(size)))
        }
        "ExtentsCFrame" => {
            let (center, _) = part_bounds(inst);
            Some(lua_cframe(lua, CFrame(Mat4::from_translation(center))))
        }
        "AssemblyLinearVelocity" | "Velocity" => {
            Some(lua_vector3(lua, vector3_of(inst, "AssemblyLinearVelocity")))
        }
        "AssemblyAngularVelocity" | "RotVelocity" => {
            Some(lua_vector3(lua, vector3_of(inst, "AssemblyAngularVelocity")))
        }
        "CenterOfMass" | "AssemblyCenterOfMass" => {
            // Uniform-density box approximation: exact for Parts,
            // approximate for MeshParts (no mesh geometry is loaded).
            let position = part_cframe(inst).0.w_axis.truncate();
            Some(lua_vector3(lua, Vector3(position)))
        }
        "AssemblyRootPart" => Some(instance_to_lua(lua, *inst)),
        "brickColor" => {
            // Deprecated alias: both names read the BrickColor storage. An
            // unstored value falls back to the same resolution as the
            // capital-named property, which is a migration onto Color.
            let value = dom_prop(inst, "BrickColor").or_else(|| {
                let info = find_property_info(inst.class_name, "BrickColor")?;
                migration::get(inst, &info).or_else(|| info.value_default.cloned())
            });
            Some(match value {
                Some(value) => LuaValue::dom_value_to_lua(lua, &value).map_err(LuaError::from),
                None => Ok(LuaValue::Nil),
            })
        }
        "LocalTransparencyModifier" => {
            Some(match dom_prop(inst, "LocalTransparencyModifier") {
                Some(DomValue::Float32(value)) => Ok(LuaValue::Number(f64::from(value))),
                Some(DomValue::Float64(value)) => Ok(LuaValue::Number(value)),
                _ => Ok(LuaValue::Number(0.0)),
            })
        }
        _ => None,
    }
}

fn class_property_set(
    lua: &Lua,
    inst: &Instance,
    prop_name: &str,
    value: &LuaValue,
) -> Option<LuaResult<()>> {
    // Dispatch on the property name first: the class checks are only paid for
    // the members that exist somewhere in the hierarchy.
    match prop_name {
        "Transparency" | "Reflectance" | "Size" | "CFrame" | "Position" | "Orientation"
        | "Rotation" | "brickColor" | "AssemblyLinearVelocity" | "Velocity"
        | "AssemblyAngularVelocity" | "RotVelocity" | "ExtentsSize" | "ExtentsCFrame"
        | "CenterOfMass" | "AssemblyCenterOfMass" | "AssemblyRootPart"
        | "LocalTransparencyModifier" => {
            if !class_is_a(inst.class_name, "BasePart").unwrap_or(false) {
                return None;
            }
            match prop_name {
                "Transparency" | "Reflectance" => {
                    return Some(unit_clamped_property(lua, *inst, prop_name, value));
                }
                "Size" => return Some(set_part_size(lua, inst, value)),
                "CFrame" => return Some(set_part_cframe_property(lua, inst, value)),
                "Position" => return Some(set_part_position(lua, inst, value)),
                "Orientation" | "Rotation" => {
                    return Some(set_part_orientation(lua, inst, prop_name, value));
                }
                "brickColor" => {
                    return Some(set_alias_property(
                        lua,
                        inst,
                        "BrickColor",
                        DomType::BrickColor,
                        value,
                    ));
                }
                "AssemblyLinearVelocity" | "Velocity" => {
                    return Some(set_vector3_property(lua, inst, "AssemblyLinearVelocity", value));
                }
                "AssemblyAngularVelocity" | "RotVelocity" => {
                    return Some(set_vector3_property(lua, inst, "AssemblyAngularVelocity", value));
                }
                "ExtentsSize" | "ExtentsCFrame" | "CenterOfMass" | "AssemblyCenterOfMass"
                | "AssemblyRootPart" => return Some(read_only_property(prop_name)),
                "LocalTransparencyModifier" => {
                    return Some(set_float_property(lua, inst, "LocalTransparencyModifier", value));
                }
                _ => {}
            }
        }
        "Value" => {
            if class_is_a(inst.class_name, "ValueBase").unwrap_or(false) {
                return Some(set_value_base_value(lua, inst, value));
            }
            return None;
        }
        // CurrentCamera is declared as a Camera reference: a different
        // Instance class is rejected, while a non-Instance value still gets
        // the generic Ref error from the property path below.
        "CurrentCamera" => {
            if !class_is_a(inst.class_name, "Workspace").unwrap_or(false) {
                return None;
            }
            if let LuaValue::UserData(ud) = value
                && let Ok(target) = ud.borrow::<Instance>()
                && !class_is_a(target.class_name, "Camera").unwrap_or(false)
            {
                return Some(Err(LuaError::RuntimeError(format!(
                    "Unable to assign property CurrentCamera. Camera expected, got {}",
                    target.get_class_name()
                ))));
            }
        }
        "PivotOffset" => {
            if class_is_a(inst.class_name, "PVInstance").unwrap_or(false) {
                return Some(set_cframe_property(lua, inst, "PivotOffset", value));
            }
            return None;
        }
        "WorldPivot" | "PrimaryPart" => {
            if !class_is_a(inst.class_name, "Model").unwrap_or(false) {
                return None;
            }
            match prop_name {
                "WorldPivot" => {
                    return Some((|| {
                        let target = cframe_property_value("WorldPivot", value)?;
                        pv_instance_pivot_to(lua, inst, target)
                    })());
                }
                "PrimaryPart" => {
                    // PrimaryPart is the one Ref property whose declared class is
                    // narrower than Instance; a non-BasePart is rejected while a
                    // non-Instance value falls through to the generic Ref error.
                    if let LuaValue::UserData(ud) = value
                        && let Ok(target) = ud.borrow::<Instance>()
                        && !class_is_a(target.class_name, "BasePart").unwrap_or(false)
                    {
                        return Some(Err(LuaError::RuntimeError(format!(
                            "Unable to assign property PrimaryPart. BasePart expected, got {}",
                            target.get_class_name()
                        ))));
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    None
}

/*
    Read-only enforcement uses the bundled reflection database (the same
    declarations the ApiDump carries): a property tagged ReadOnly, or one that
    scripts may only read, rejects assignment before any type conversion.

    The Parent/Name/Archivable trio and the derived members handled above are
    read-write in the database, so they keep their dedicated paths.
*/
fn reflected_property(
    inst: &Instance,
    name: &str,
) -> Option<&'static rbx_reflection::PropertyDescriptor<'static>> {
    let db = rbx_reflection_database::get().ok()?;
    // Walk the built-in hierarchy directly - no allocation on the common
    // path. A custom class breaks the walk, and only then is the registry
    // aware chain consulted.
    let mut current = Some(inst.class_name.as_str());
    let mut custom_in_chain = false;
    while let Some(class_name) = current {
        let Some(class) = db.classes.get(class_name) else {
            custom_in_chain = true;
            break;
        };
        if let Some(property) = class.properties.get(name) {
            return Some(property);
        }
        current = class.superclass.as_deref();
    }
    if custom_in_chain {
        for class_name in class_name_chain(inst.class_name.as_str()) {
            if let Some(property) = db
                .classes
                .get(class_name.as_str())
                .and_then(|class| class.properties.get(name))
            {
                return Some(property);
            }
        }
    }
    None
}

/// Read-only property names per class, resolved once from the reflection
/// database.
///
/// Only classes the database knows are cached: their hierarchy is immutable,
/// while custom classes can be registered at any time and are resolved with
/// the precise walk instead.
type ReadOnlyPropertySets = RwLock<HashMap<String, Arc<HashSet<String>>>>;

fn read_only_property_sets() -> &'static ReadOnlyPropertySets {
    static SETS: LazyLock<ReadOnlyPropertySets> = LazyLock::new(|| RwLock::new(HashMap::new()));
    &SETS
}

fn is_read_only_property_descriptor(property: &rbx_reflection::PropertyDescriptor) -> bool {
    property.tags.contains(&PropertyTag::ReadOnly)
        || matches!(property.scriptability, Scriptability::Read)
}

fn property_is_read_only(inst: &Instance, name: &str) -> bool {
    let class_name = inst.class_name.as_str();

    // Hot path: one read lock plus two hash lookups, no hierarchy walk.
    if let Some(set) = read_only_property_sets().read().unwrap().get(class_name) {
        return set.contains(name);
    }

    let Ok(db) = rbx_reflection_database::get() else {
        return false;
    };
    if !db.classes.contains_key(class_name) {
        // Custom class: the chain may still gain links, so nothing is cached.
        let Some(property) = reflected_property(inst, name) else {
            return false;
        };
        return is_read_only_property_descriptor(property);
    }

    // Build the class's complete read-only set once. The most derived
    // declaration of a property wins, so the chain is walked derived-first
    // and later duplicates are skipped.
    let mut set = HashSet::new();
    let mut seen = HashSet::new();
    let mut current = Some(class_name);
    while let Some(current_name) = current {
        let Some(class) = db.classes.get(current_name) else {
            break;
        };
        for (property_name, property) in &class.properties {
            let property_name: &str = property_name.as_ref();
            if !seen.insert(property_name) {
                continue;
            }
            if is_read_only_property_descriptor(property) {
                set.insert(property_name.to_string());
            }
        }
        current = class.superclass.as_deref();
    }
    let is_read_only = set.contains(name);
    read_only_property_sets()
        .write()
        .unwrap()
        .insert(class_name.to_string(), Arc::new(set));
    is_read_only
}


// ---------------------------------------------------------------------------
// Property value casting
//
// The engine binds property writes per declared type: booleans use Lua
// truthiness, strings accept numbers, numbers accept numeric strings, and
// everything else must be the exact Roblox datatype. Type errors follow the
// engine's wording, "Unable to assign property X. Y expected, got Z".
// ---------------------------------------------------------------------------

fn lua_truthy(value: &LuaValue) -> bool {
    !matches!(value, LuaValue::Nil | LuaValue::Boolean(false))
}

fn lua_value_type_name(value: &LuaValue) -> String {
    match value {
        LuaValue::Nil => "nil".to_string(),
        LuaValue::Boolean(_) => "boolean".to_string(),
        LuaValue::Number(_) | LuaValue::Integer(_) => "number".to_string(),
        LuaValue::String(_) => "string".to_string(),
        LuaValue::Table(_) => "table".to_string(),
        LuaValue::Function(_) => "function".to_string(),
        LuaValue::Thread(_) => "thread".to_string(),
        LuaValue::UserData(ud) => {
            if ud.borrow::<Instance>().is_ok() {
                "Instance".to_string()
            } else if ud.borrow::<EnumItem>().is_ok() {
                "EnumItem".to_string()
            } else if ud.borrow::<Vector3>().is_ok() {
                "Vector3".to_string()
            } else if ud.borrow::<CFrame>().is_ok() {
                "CFrame".to_string()
            } else if ud.borrow::<Color3>().is_ok() {
                "Color3".to_string()
            } else if ud.borrow::<BrickColor>().is_ok() {
                "BrickColor".to_string()
            } else if ud.borrow::<UDim2>().is_ok() {
                "UDim2".to_string()
            } else if ud.borrow::<Vector2>().is_ok() {
                "Vector2".to_string()
            } else {
                "userdata".to_string()
            }
        }
        _ => "userdata".to_string(),
    }
}

fn assign_error(prop_name: &str, expected: &str, got: &str) -> LuaError {
    LuaError::RuntimeError(format!(
        "Unable to assign property {prop_name}. {expected} expected, got {got}"
    ))
}

fn assign_expected(prop_name: &str, expected: &str, value: &LuaValue) -> LuaError {
    assign_error(prop_name, expected, &lua_value_type_name(value))
}

fn dom_type_expected_name(ty: DomType) -> &'static str {
    match ty {
        DomType::Bool => "bool",
        DomType::Int32 => "int",
        DomType::Int64 => "int64",
        DomType::Float32 => "float",
        DomType::Float64 => "double",
        DomType::String => "string",
        DomType::CFrame => "CoordinateFrame",
        DomType::Ref => "Instance",
        other => other.variant_name().unwrap_or("Variant"),
    }
}

fn parse_luau_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return i64::from_str_radix(hex, 16).ok().map(|value| value as f64);
    }
    trimmed.parse::<f64>().ok()
}

fn cast_type_name(value: &LuaValue) -> String {
    match value {
        LuaValue::Nil => "null".to_string(),
        LuaValue::Boolean(_) => "bool".to_string(),
        LuaValue::Number(_) => "double".to_string(),
        LuaValue::Integer(_) => "int".to_string(),
        LuaValue::String(_) => "string".to_string(),
        LuaValue::Table(_) => "Array".to_string(),
        LuaValue::Function(_) => "Function".to_string(),
        LuaValue::Thread(_) => "Thread".to_string(),
        other => lua_value_type_name(other),
    }
}

fn cast_i64(value: &LuaValue, expected: &str) -> LuaResult<i64> {
    match value {
        LuaValue::Number(n) => Ok(*n as i64),
        LuaValue::Integer(i) => Ok(*i),
        LuaValue::String(s) => parse_luau_number(&s.to_string_lossy())
            .map(|n| n as i64)
            .ok_or_else(|| LuaError::RuntimeError(format!("Unable to cast string to {expected}"))),
        other => Err(LuaError::RuntimeError(format!(
            "Unable to cast {} to {expected}",
            cast_type_name(other)
        ))),
    }
}

fn cast_f64(value: &LuaValue, expected: &str) -> LuaResult<f64> {
    match value {
        LuaValue::Number(n) => Ok(*n),
        LuaValue::Integer(i) => Ok(*i as f64),
        // C-API number conversion: non-numeric strings become 0.
        LuaValue::String(s) => Ok(parse_luau_number(&s.to_string_lossy()).unwrap_or(0.0)),
        other => Err(LuaError::RuntimeError(format!(
            "Unable to cast {} to {expected}",
            cast_type_name(other)
        ))),
    }
}

fn vector3_property_value(prop_name: &str, value: &LuaValue) -> LuaResult<Vector3> {
    match value {
        LuaValue::String(_) => Err(LuaError::RuntimeError(
            "Unable to cast string to Vector3".to_string(),
        )),
        LuaValue::UserData(ud) => match ud.borrow::<Vector3>() {
            Ok(vector) => Ok(*vector),
            Err(_) => Err(assign_expected(prop_name, "Vector3", value)),
        },
        _ => Err(assign_expected(prop_name, "Vector3", value)),
    }
}

fn cframe_property_value(prop_name: &str, value: &LuaValue) -> LuaResult<CFrame> {
    match value {
        LuaValue::UserData(ud) => match ud.borrow::<CFrame>() {
            Ok(cframe) => Ok(*cframe),
            Err(_) => Err(assign_expected(prop_name, "CoordinateFrame", value)),
        },
        _ => Err(assign_expected(prop_name, "CoordinateFrame", value)),
    }
}

/**
    Converts a Lua value into the dom variant a reflected property stores.

    Primitive types follow the engine binders (truthiness for bool, numeric
    conversion for strings, number/string conversion for the numeric types);
    datatypes must match exactly and report the engine's assignment error.
*/
fn cast_property_value(
    lua: &Lua,
    prop_name: &str,
    ty: DomType,
    value: &LuaValue,
) -> LuaResult<DomValue> {
    match ty {
        DomType::Bool => Ok(DomValue::Bool(lua_truthy(value))),
        DomType::String => match value {
            LuaValue::String(s) => Ok(DomValue::String(s.to_string_lossy().to_owned())),
            LuaValue::Number(n) => Ok(DomValue::String(format_luau_number(*n))),
            LuaValue::Integer(i) => Ok(DomValue::String(i.to_string())),
            other => Err(assign_expected(prop_name, "string", other)),
        },
        DomType::Int32 => cast_i64(value, "int").map(|n| DomValue::Int32(n as i32)),
        DomType::Int64 => cast_i64(value, "int64").map(DomValue::Int64),
        DomType::Float32 => cast_f64(value, "float").map(|n| DomValue::Float32(n as f32)),
        DomType::Float64 => cast_f64(value, "double").map(DomValue::Float64),
        _ => {
            if value.is_nil()
                && matches!(
                    ty,
                    DomType::Ref | DomType::OptionalCFrame | DomType::PhysicalProperties
                )
            {
                return value.lua_to_dom_value(lua, Some(ty)).map_err(LuaError::from);
            }
            if matches!(value, LuaValue::String(_)) && ty == DomType::Vector3 {
                return Err(LuaError::RuntimeError(
                    "Unable to cast string to Vector3".to_string(),
                ));
            }
            match value.lua_to_dom_value(lua, Some(ty)) {
                Ok(dom_value) => Ok(dom_value),
                Err(_) => Err(assign_error(
                    prop_name,
                    dom_type_expected_name(ty),
                    &lua_value_type_name(value),
                )),
            }
        }
    }
}

fn round_half_away(value: f64) -> i64 {
    if value.is_nan() {
        0
    } else if value >= 0.0 {
        (value + 0.5).floor() as i64
    } else {
        (value - 0.5).ceil() as i64
    }
}

/**
    ValueBase.Value: each class declares its own Value type in the dump.

    IntValue is int64 and rounds halfway cases away from zero, BoolValue uses
    Lua truthiness, StringValue accepts only a string, NumberValue only a
    number, and ObjectValue an Instance or nil. Changed carries the new value.
*/
fn set_value_base_value(lua: &Lua, inst: &Instance, value: &LuaValue) -> LuaResult<()> {
    let class_name = inst.get_class_name();
    let dom_value = if class_name == "IntValue" || class_name == "IntConstrainedValue" {
        // int64 Value: numbers round halfway cases away from zero. Numeric
        // strings go through the same conversion; enum items store their
        // numeric value.
        let number = match value {
            LuaValue::Number(n) => *n,
            LuaValue::Integer(i) => *i as f64,
            LuaValue::String(s) => parse_luau_number(&s.to_string_lossy()).ok_or_else(|| {
                LuaError::RuntimeError("Unable to cast string to int64".to_string())
            })?,
            LuaValue::UserData(ud) => match ud.borrow::<EnumItem>() {
                Ok(item) => f64::from(item.value),
                Err(_) => return Err(assign_expected("Value", "number", value)),
            },
            other => {
                return Err(LuaError::RuntimeError(format!(
                    "Unable to cast {} to int64",
                    cast_type_name(other)
                )));
            }
        };
        DomValue::Int64(round_half_away(number))
    } else if class_name == "BoolValue" {
        DomValue::Bool(lua_truthy(value))
    } else if class_name == "StringValue" {
        match value {
            LuaValue::String(s) => DomValue::String(s.to_string_lossy().to_owned()),
            other => return Err(assign_expected("Value", "string", other)),
        }
    } else if class_name == "NumberValue" {
        match value {
            LuaValue::Number(n) => DomValue::Float64(*n),
            LuaValue::Integer(i) => DomValue::Float64(*i as f64),
            other => return Err(assign_expected("Value", "number", other)),
        }
    } else if class_name == "ObjectValue" {
        match value {
            LuaValue::Nil => DomValue::Ref(DomRef::none()),
            LuaValue::UserData(ud) => match ud.borrow::<Instance>() {
                Ok(target) => DomValue::Ref(target.dom_ref),
                Err(_) => return Err(assign_expected("Value", "Instance", value)),
            },
            other => return Err(assign_expected("Value", "Instance", other)),
        }
    } else {
        let Some(info) = find_property_info(inst.class_name, "Value") else {
            return Err(LuaError::RuntimeError(format!(
                "Value is not a valid member of {inst}"
            )));
        };
        let Some(dom_type) = info.value_type else {
            return Err(LuaError::RuntimeError(
                "Failed to set property 'Value' - malformed property info".to_string(),
            ));
        };
        cast_property_value(lua, "Value", dom_type, value)?
    };

    if dom_value_eq(dom_prop(inst, "Value").as_ref(), &dom_value) {
        return Ok(());
    }
    inst.set_property("Value", dom_value.clone());
    fire_property_changed(lua, *inst, "Value", Some(&dom_value));
    Ok(())
}

fn set_alias_property(
    lua: &Lua,
    inst: &Instance,
    target: &str,
    ty: DomType,
    value: &LuaValue,
) -> LuaResult<()> {
    let dom_value = cast_property_value(lua, target, ty, value)?;
    store_property(lua, *inst, target, dom_value)
}

fn set_part_size(lua: &Lua, inst: &Instance, value: &LuaValue) -> LuaResult<()> {
    let size = vector3_property_value("Size", value)?;
    let axes = [size.0.x, size.0.y, size.0.z];
    // A NaN axis is rejected outright; the engine keeps the previous size.
    if axes.iter().any(|axis| axis.is_nan()) {
        return Ok(());
    }
    // BasePart.Size is clamped to [0.001, 2048] per axis.
    let clamped = Vec3::new(
        axes[0].clamp(0.001, 2048.0),
        axes[1].clamp(0.001, 2048.0),
        axes[2].clamp(0.001, 2048.0),
    );
    store_property(lua, *inst, "Size", DomValue::Vector3(dom_vector3(clamped)))
}

/**
    Stores a new transform and reports every property it changes.

    `assigned` is the property the user wrote. CFrame is the storage property,
    and Position is derived from it, so each one that genuinely changed fires
    its own changed signal exactly once.
*/
fn set_part_transform(
    lua: &Lua,
    inst: &Instance,
    target: CFrame,
    assigned: &str,
) -> LuaResult<()> {
    let old = part_cframe(inst);
    if old == target {
        return Ok(());
    }
    inst.set_property("CFrame", DomValue::CFrame(target.into()));
    let position_changed = old.0.w_axis.truncate() != target.0.w_axis.truncate();
    signals::fire_property_changed(lua, *inst, assigned);
    if assigned != "CFrame" {
        signals::fire_property_changed(lua, *inst, "CFrame");
    }
    if position_changed && assigned != "Position" {
        signals::fire_property_changed(lua, *inst, "Position");
    }
    Ok(())
}

fn set_part_cframe_property(lua: &Lua, inst: &Instance, value: &LuaValue) -> LuaResult<()> {
    let target = cframe_property_value("CFrame", value)?;
    set_part_transform(lua, inst, target, "CFrame")
}

fn unit_clamped_property(
    lua: &Lua,
    inst: Instance,
    prop_name: &str,
    value: &LuaValue,
) -> LuaResult<()> {
    let number = cast_f64(value, "float")? as f32;
    if number.is_nan() {
        return Err(LuaError::RuntimeError(format!(
            "Unable to assign property {prop_name}. NaN is not allowed"
        )));
    }
    store_property(lua, inst, prop_name, DomValue::Float32(number.clamp(0.0, 1.0)))
}

fn set_part_position(lua: &Lua, inst: &Instance, value: &LuaValue) -> LuaResult<()> {
    let position = vector3_property_value("Position", value)?;
    let cframe = part_cframe(inst);
    let target = CFrame(Mat4::from_cols(
        cframe.0.x_axis,
        cframe.0.y_axis,
        cframe.0.z_axis,
        position.0.extend(1.0),
    ));
    set_part_transform(lua, inst, target, "Position")
}

fn set_part_orientation(
    lua: &Lua,
    inst: &Instance,
    prop_name: &str,
    value: &LuaValue,
) -> LuaResult<()> {
    let angles = vector3_property_value(prop_name, value)?;
    let radians = angles.0 * (std::f32::consts::PI / 180.0);
    let rotation = Mat4::from_euler(EulerRot::XYZ, radians.x, radians.y, radians.z);
    let target = CFrame(Mat4::from_cols(
        rotation.x_axis,
        rotation.y_axis,
        rotation.z_axis,
        part_cframe(inst).0.w_axis,
    ));
    set_part_transform(lua, inst, target, prop_name)
}

fn set_vector3_property(lua: &Lua, inst: &Instance, name: &str, value: &LuaValue) -> LuaResult<()> {
    let vector = vector3_property_value(name, value)?;
    store_property(lua, *inst, name, DomValue::Vector3(dom_vector3(vector.0)))
}

fn set_float_property(lua: &Lua, inst: &Instance, name: &str, value: &LuaValue) -> LuaResult<()> {
    let number = cast_f64(value, "float")? as f32;
    store_property(lua, *inst, name, DomValue::Float32(number))
}

fn set_cframe_property(lua: &Lua, inst: &Instance, name: &str, value: &LuaValue) -> LuaResult<()> {
    let cframe = cframe_property_value(name, value)?;
    store_property(lua, *inst, name, DomValue::CFrame(cframe.into()))
}

fn read_only_property(prop_name: &str) -> LuaResult<()> {
    Err(LuaError::RuntimeError(format!(
        "Unable to assign property {prop_name}. Property is read only"
    )))
}

pub(crate) fn format_luau_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn roblox_type_name(value: &LuaValue) -> String {
    match value {
        LuaValue::Nil => "nil".to_string(),
        LuaValue::Boolean(_) => "bool".to_string(),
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

/**
    Casts a Lua value to a string the way the engine's native bindings do:
    strings pass through and numbers format like Luau's `tostring`.
*/
pub(crate) fn cast_string_arg(value: &LuaValue) -> LuaResult<String> {
    match value {
        LuaValue::String(s) => Ok(s.to_string_lossy().to_owned()),
        LuaValue::Number(n) => Ok(format_luau_number(*n)),
        LuaValue::Integer(i) => Ok(i.to_string()),
        LuaValue::Nil => Err(LuaError::RuntimeError(
            "Argument 1 missing or nil".to_string(),
        )),
        other => Err(LuaError::RuntimeError(format!(
            "Unable to cast {} to string",
            roblox_type_name(other)
        ))),
    }
}

/**
    Raw Lua type name, spelled the way the engine's argument errors spell it.
*/
pub(crate) fn lua_type_name(value: &LuaValue) -> &'static str {
    match value {
        LuaValue::Nil => "nil",
        LuaValue::Boolean(_) => "boolean",
        LuaValue::Number(_) | LuaValue::Integer(_) => "number",
        LuaValue::String(_) => "string",
        LuaValue::Table(_) => "table",
        LuaValue::Function(_) => "function",
        LuaValue::Thread(_) => "thread",
        _ => "userdata",
    }
}

/**
    Validates the first argument of `FindFirstChild` / `FindFirstDescendant`.

    The engine checks the string before anything else, and the presence of a
    second argument changes the report: a non-string with a flag present gets
    only the expected type, a lone nil gets the missing-argument error, and
    any other value gets the full `string expected, got <type>`.
*/
fn strict_name_arg(values: &[LuaValue], method: &str) -> LuaResult<String> {
    let value = multi_arg(values, 0);
    if let LuaValue::String(name) = &value {
        return Ok(name.to_string_lossy());
    }
    if values.get(1).is_some_and(|second| !second.is_nil()) {
        return Err(LuaError::RuntimeError(format!(
            "bad argument #1 to '{method}' (string expected)"
        )));
    }
    if value.is_nil() {
        return Err(LuaError::RuntimeError(format!(
            "missing argument #1 to '{method}' (string expected)"
        )));
    }
    Err(LuaError::RuntimeError(format!(
        "bad argument #1 to '{method}' (string expected, got {})",
        lua_type_name(&value)
    )))
}

/**
    Validates the strict boolean flag of `FindFirstChild`.

    Unlike `FindFirstChildWhichIsA`, the engine does not coerce numbers here.
*/
fn strict_bool_flag(values: &[LuaValue], method: &str) -> LuaResult<bool> {
    match values.get(1) {
        None | Some(LuaValue::Nil) => Ok(false),
        Some(LuaValue::Boolean(value)) => Ok(*value),
        Some(other) => Err(LuaError::RuntimeError(format!(
            "bad argument #2 to '{method}' (boolean expected, got {})",
            lua_type_name(other)
        ))),
    }
}

/**
    Coerces a name argument like `lua_tostring`: strings pass through,
    numbers format, and everything else falls back to "".

    The ancestor lookups accept values this way instead of validating a type.
*/
fn lenient_name_arg(lua: &Lua, values: &[LuaValue], method: &str) -> LuaResult<String> {
    let value = multi_arg(values, 0);
    if value.is_nil() {
        return Err(LuaError::RuntimeError(format!(
            "missing argument #1 to '{method}' (string expected)"
        )));
    }
    Ok(lua
        .coerce_string(value)?
        .map(|text| text.to_string_lossy())
        .unwrap_or_default())
}

fn cast_bool_arg(value: &LuaValue) -> LuaResult<bool> {
    match value {
        LuaValue::Boolean(b) => Ok(*b),
        LuaValue::Nil => Ok(false),
        // Numbers convert by truthiness in the bindings that accept them.
        LuaValue::Number(n) => Ok(*n != 0.0),
        LuaValue::Integer(i) => Ok(*i != 0),
        other => Err(LuaError::RuntimeError(format!(
            "Unable to cast {} to bool",
            cast_bool_type_name(other)
        ))),
    }
}

/**
    Roblox-facing type name used by `Unable to cast X to bool`.
*/
fn cast_bool_type_name(value: &LuaValue) -> String {
    match value {
        LuaValue::String(_) => "string".to_string(),
        LuaValue::Function(_) => "Function".to_string(),
        LuaValue::Thread(_) => "Thread".to_string(),
        LuaValue::Table(_) => "Array".to_string(),
        LuaValue::UserData(ud) => {
            if ud.borrow::<Instance>().is_ok() {
                "Instance".to_string()
            } else if let Ok(item) = ud.borrow::<EnumItem>() {
                item.parent.desc.name.to_string()
            } else {
                "userdata".to_string()
            }
        }
        other => lua_type_name(other).to_string(),
    }
}

fn instance_archivable(inst: &Instance) -> bool {
    // NOTE: `Archivable` defaults to true; only an explicit false opts out.
    !matches!(
        inst.get_property("Archivable"),
        Some(DomValue::Bool(false))
    )
}

fn prune_non_archivable(root: &Instance) {
    let mut stack = vec![*root];
    while let Some(node) = stack.pop() {
        for child in node.get_children() {
            if instance_archivable(&child) {
                stack.push(child);
            } else {
                let mut child = child;
                child.destroy();
            }
        }
    }
}

fn ancestors_of(start: Option<Instance>) -> Vec<Instance> {
    let mut ancestors = Vec::new();
    let mut current = start;
    while let Some(parent) = current {
        ancestors.push(parent);
        current = parent.get_parent();
    }
    ancestors
}

fn clear_primary_part_if(lua: &Lua, parent: Instance, child_ref: DomRef) {
    if let Some(DomValue::Ref(referent)) = parent.get_property("PrimaryPart")
        && referent == child_ref
    {
        parent.remove_property("PrimaryPart");
        signals::fire_property_changed(lua, parent, "PrimaryPart");
    }
}

pub(crate) fn set_parent_lua(lua: &Lua, this: Instance, parent_inst: Option<Instance>) -> LuaResult<()> {
    let old_parent = this.get_parent();
    // Re-assigning the current parent (including nil -> nil) is a no-op:
    // no transfer, no events. get_parent() already treats the dom root as
    // no parent, so this also covers orphaned instances.
    if old_parent == parent_inst {
        return Ok(());
    }

    if let Some(parent) = parent_inst {
        if parent.is_destroyed() {
            return Err(LuaError::RuntimeError(
                "Failed to set Parent - parent instance has been destroyed".to_string(),
            ));
        }
        if parent.dom_id == this.dom_id && parent == this {
            return Err(LuaError::RuntimeError(format!(
                "Attempt to set {this} as its own parent"
            )));
        }
        if parent.dom_id == this.dom_id
            && parent
                .find_ancestor(|ancestor| ancestor.referent() == this.dom_ref)
                .is_some()
        {
            return Err(LuaError::RuntimeError(format!(
                "Attempt to set parent of {this} to {} would result in circular reference",
                parent.get_full_name()
            )));
        }
    }

    // The Parent of the DataModel and of the service singletons under it is
    // locked; a service instance created as an ordinary object stays movable
    // until it is parented into a DataModel.
    if this.get_class_name() == data_model::CLASS_NAME
        || (old_parent.is_some_and(|parent| parent.get_class_name() == data_model::CLASS_NAME)
            && class_is_a_service(this.class_name).unwrap_or(false))
    {
        return Err(LuaError::RuntimeError(format!(
            "The Parent property of {} is locked",
            effective_instance_name(&this)
        )));
    }

    let mut subtree = vec![this];
    subtree.extend(this.get_descendants_preorder());
    let old_ancestors = ancestors_of(old_parent);

    // DescendantRemoving fires immediately before a descendant is removed,
    // so it runs before the move; ChildRemoved (below) fires after it.
    if old_parent.is_some() {
        for node in &subtree {
            let value = instance_value(lua, *node);
            for ancestor in &old_ancestors {
                signals::fire(lua, *ancestor, "event:DescendantRemoving", &[value.clone()]);
            }
        }
    }

    let old_dom_id = this.dom_id;
    let moved = this.set_parent(parent_inst);
    let mut this = this;

    // A cross-dom transfer moves this instance (and its descendants) into
    // the parent's dom. Re-key cached userdata and fix up the local copies
    // above so signal targets and event arguments use the new dom.
    if let Some(new_dom_id) = parent_inst.map(|p| p.dom_id)
        && new_dom_id != old_dom_id
    {
        rekey_cache_after_transfer(lua, old_dom_id, new_dom_id, &moved)?;
        this.dom_id = new_dom_id;
        for node in &mut subtree {
            node.dom_id = new_dom_id;
        }
    }

    if let Some(old_parent) = old_parent {
        signals::fire(
            lua,
            old_parent,
            "event:ChildRemoved",
            &[instance_value(lua, this)],
        );
    }

    if let Some(new_parent) = parent_inst {
        let new_ancestors = ancestors_of(Some(new_parent));
        signals::fire(
            lua,
            new_parent,
            "event:ChildAdded",
            &[instance_value(lua, this)],
        );
        for node in &subtree {
            let value = instance_value(lua, *node);
            for ancestor in &new_ancestors {
                signals::fire(lua, *ancestor, "event:DescendantAdded", &[value.clone()]);
            }
        }
    }

    for node in &subtree {
        let parent_value = node
            .get_parent()
            .map(|parent| instance_value(lua, parent))
            .unwrap_or(LuaValue::Nil);
        signals::fire(
            lua,
            *node,
            "event:AncestryChanged",
            &[instance_value(lua, *node), parent_value],
        );
    }

    signals::fire_property_changed(lua, this, "Parent");

    if let Some(old_parent) = old_parent {
        clear_primary_part_if(lua, old_parent, this.dom_ref);
    }

    Ok(())
}

fn destroy_instance_lua(lua: &Lua, inst: Instance) {
    if inst.is_destroyed() {
        return;
    }

    let mut subtree = vec![inst];
    subtree.extend(inst.get_descendants_preorder());
    let parent = inst.get_parent();
    let tag_snapshot: Vec<(Instance, Vec<String>)> =
        subtree.iter().map(|node| (*node, node.get_tags())).collect();
    // Snapshot the tree before any handler runs: the fired events describe
    // the ancestry each node had when the destroy started, even if a handler
    // reparents something in the middle.
    let parents: Vec<Option<Instance>> = subtree.iter().map(Instance::get_parent).collect();
    let ancestors: Vec<Vec<Instance>> = parents.iter().map(|p| ancestors_of(*p)).collect();
    let names: Vec<(Instance, String)> = subtree
        .iter()
        .map(|node| (*node, effective_instance_name(node)))
        .collect();

    for node in &subtree {
        signals::fire(lua, *node, "event:Destroying", &[]);
    }

    // DescendantRemoving is an "immediately before removal" event, so it
    // still sees the whole original tree; ChildRemoved is an "after" event
    // and is fired once the dom entries are gone.
    for (node, node_ancestors) in subtree.iter().zip(&ancestors) {
        let value = instance_value(lua, *node);
        for ancestor in node_ancestors {
            signals::fire(lua, *ancestor, "event:DescendantRemoving", &[value.clone()]);
        }
    }

    // Destroyed instances stay addressable from Lua (`Name`, `GetFullName`)
    // while their dom entry disappears - snapshot the names first.
    for (node, name) in &names {
        remember_destroyed_name_value(lua, *node, name.clone());
    }

    let mut inst = inst;
    inst.destroy();

    // ChildRemoved fires after the removal, per node on its former parent.
    for (node, node_parent) in subtree.iter().zip(&parents) {
        if let Some(node_parent) = node_parent {
            signals::fire(
                lua,
                *node_parent,
                "event:ChildRemoved",
                &[instance_value(lua, *node)],
            );
        }
    }

    for node in &subtree {
        signals::fire(
            lua,
            *node,
            "event:AncestryChanged",
            &[instance_value(lua, *node), LuaValue::Nil],
        );
        // Destroy clears (and locks) each node's Parent, so Changed reports
        // it for every node in the subtree, not only the root.
        signals::fire_property_changed(lua, *node, "Parent");
    }

    if let Some(parent) = parent {
        clear_primary_part_if(lua, parent, inst.dom_ref);
    }

    // Destroying disconnects every connection owned by the destroyed
    // subtree (the engine invalidates them rather than leaving them live).
    for node in &subtree {
        signals::disconnect_instance(lua, *node);
    }

    for (node, tags) in &tag_snapshot {
        for tag in tags {
            collection_service::notify_tag_removed_after_destroy(lua, node, tag);
        }
    }
}

fn clear_children_lua(lua: &Lua, inst: Instance) {
    if inst.is_destroyed() {
        return;
    }
    // Real Roblox destroys every child (they become unusable after
    // ClearAllChildren) - pinned by tests/roblox/instance/methods/
    // ClearAllChildren.luau. The full destroy path keeps every signal
    // (Destroying / ChildRemoved / DescendantRemoving / AncestryChanged)
    // firing correctly per node.
    for child in inst.get_children() {
        destroy_instance_lua(lua, child);
    }
}

fn clone_method(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    if class_is_a_service(this.get_class_name()) == Some(true) {
        return Err(LuaError::RuntimeError(format!(
            "'{}' is a service and cannot be cloned",
            this.get_class_name()
        )));
    }
    if !instance_archivable(this) {
        return Ok(LuaValue::Nil);
    }
    let cloned = this.clone_instance();
    prune_non_archivable(&cloned);
    instance_to_lua(lua, cloned)
}

fn destroy_function(
    lua: &Lua,
    (this_ud, _args): (LuaAnyUserData, LuaMultiValue),
) -> LuaResult<()> {
    let inst = { *this_ud.borrow::<Instance>()? };
    destroy_instance_lua(lua, inst);
    Ok(())
}

fn clear_children_function(
    lua: &Lua,
    (this_ud, _args): (LuaAnyUserData, LuaMultiValue),
) -> LuaResult<()> {
    let inst = { *this_ud.borrow::<Instance>()? };
    clear_children_lua(lua, inst);
    Ok(())
}

fn get_children_method(lua: &Lua, this: &Instance, (): ()) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    instances_to_lua(lua, this.get_children())
}

/**
    Recursive search in the engine's order: every direct child is tested
    first, then each child's subtree is searched depth-first, in child order.

    This is the order of `FindFirstChild(name, true)` and
    `FindFirstDescendant`, not the breadth-first order of a dom walk.
*/
fn find_child_recursive(
    this: &Instance,
    predicate: &impl Fn(&DomInstance) -> bool,
) -> Option<Instance> {
    // The whole walk runs under one dom lock, reading children straight from
    // the borrowed dom instead of locking and collecting a Vec per node.
    // Predicates see `DomInstance`s and must not re-enter the dom.
    this.with_dom(|dom| {
        let root = dom.get_by_ref(this.dom_ref)?;
        root.children()
            .iter()
            .find_map(|child_ref| test_child(dom, this.dom_id, *child_ref, predicate))
            .or_else(|| {
                root.children().iter().find_map(|child_ref| {
                    find_child_recursive_in(dom, this.dom_id, *child_ref, predicate)
                })
            })
    })
}

/// Tests one node's direct children, returning the first match.
fn test_child(
    dom: &rbx_dom_weak::WeakDom,
    dom_id: super::dom_registry::DomId,
    child_ref: rbx_dom_weak::types::Ref,
    predicate: &impl Fn(&DomInstance) -> bool,
) -> Option<Instance> {
    let child = dom.get_by_ref(child_ref)?;
    predicate(child).then(|| Instance::from_dom_instance(dom_id, child_ref, child))
}

/// Depth-first continuation of `find_child_recursive`: tests `node_ref`'s
/// children first, then each child's subtree, in order.
fn find_child_recursive_in(
    dom: &rbx_dom_weak::WeakDom,
    dom_id: super::dom_registry::DomId,
    node_ref: rbx_dom_weak::types::Ref,
    predicate: &impl Fn(&DomInstance) -> bool,
) -> Option<Instance> {
    let node = dom.get_by_ref(node_ref)?;
    node.children()
        .iter()
        .find_map(|child_ref| test_child(dom, dom_id, *child_ref, predicate))
        .or_else(|| {
            node.children().iter().find_map(|child_ref| {
                find_child_recursive_in(dom, dom_id, *child_ref, predicate)
            })
        })
}

/**
    Recursive `FindFirstChildWhichIsA`: per child, test `IsA` and then descend
    into that child before moving to the next sibling (engine preorder).

    Like `find_child_recursive`, the walk holds the dom lock once.
*/
fn find_child_which_is_a_recursive(this: &Instance, class_name: &str) -> Option<Instance> {
    this.with_dom(|dom| {
        let root = dom.get_by_ref(this.dom_ref)?;
        root.children()
            .iter()
            .find_map(|child_ref| find_which_is_a_in(dom, this.dom_id, *child_ref, class_name))
    })
}

fn find_which_is_a_in(
    dom: &rbx_dom_weak::WeakDom,
    dom_id: super::dom_registry::DomId,
    node_ref: rbx_dom_weak::types::Ref,
    class_name: &str,
) -> Option<Instance> {
    let node = dom.get_by_ref(node_ref)?;
    if class_is_a(node.class, class_name).unwrap_or(false) {
        return Some(Instance::from_dom_instance(dom_id, node_ref, node));
    }
    node.children()
        .iter()
        .find_map(|child_ref| find_which_is_a_in(dom, dom_id, *child_ref, class_name))
}

fn find_first_child(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    // The engine validates the name before the recursive flag.
    let name = strict_name_arg(&values, "FindFirstChild")?;
    let recursive = strict_bool_flag(&values, "FindFirstChild")?;
    if recursive {
        opt_instance_to_lua(
            lua,
            find_child_recursive(this, &|child: &DomInstance| child.name == name),
        )
    } else {
        opt_instance_to_lua(
            lua,
            this.find_child(|child: &DomInstance| child.name == name),
        )
    }
}

fn find_first_child_of_class(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    // FindFirstChildOfClass takes no recursive flag in Roblox; any extra
    // arguments are ignored.
    let class_name = match multi_arg(&values, 0) {
        LuaValue::String(name) => name.to_string_lossy(),
        LuaValue::Nil => {
            return Err(LuaError::RuntimeError(
                "missing argument #1 to 'FindFirstChildOfClass' (string expected)".to_string(),
            ));
        }
        _ => {
            return Err(LuaError::RuntimeError(
                "invalid argument #1 to 'FindFirstChildOfClass' (string expected)".to_string(),
            ));
        }
    };
    opt_instance_to_lua(
        lua,
        this.find_child(|child: &DomInstance| child.class == class_name),
    )
}

fn find_first_child_which_is_a(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    // The engine converts the recursive flag before it looks at the class name.
    let recursive = match values.get(1) {
        Some(value) => cast_bool_arg(value)?,
        None => false,
    };
    let class_name = match multi_arg(&values, 0) {
        LuaValue::Nil => {
            return Err(LuaError::RuntimeError(
                "Argument 1 missing or nil".to_string(),
            ));
        }
        value => class_value_name(lua, &value)?,
    };
    if recursive {
        opt_instance_to_lua(lua, find_child_which_is_a_recursive(this, &class_name))
    } else {
        opt_instance_to_lua(
            lua,
            this.find_child(|child: &DomInstance| class_is_a(child.class, &class_name).unwrap_or(false)),
        )
    }
}

/**
    Coerces the class-name argument of `FindFirstChildWhichIsA` the way the
    engine does: strings pass through, instances answer their name, numbers
    format, and every other value becomes "".
*/
fn class_value_name(lua: &Lua, value: &LuaValue) -> LuaResult<String> {
    Ok(match value {
        LuaValue::String(name) => name.to_string_lossy(),
        LuaValue::UserData(ud) => match ud.borrow::<Instance>() {
            Ok(inst) if inst.is_destroyed() => destroyed_name(lua, *inst),
            Ok(inst) => inst.get_name(),
            Err(_) => String::new(),
        },
        LuaValue::Number(n) => format_luau_number(*n),
        LuaValue::Integer(i) => i.to_string(),
        _ => String::new(),
    })
}

fn find_first_ancestor(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    let name = lenient_name_arg(lua, &values, "FindFirstAncestor")?;
    opt_instance_to_lua(lua, this.find_ancestor(|child| child.name == name))
}

fn find_first_ancestor_of_class(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    let class_name = lenient_name_arg(lua, &values, "FindFirstAncestorOfClass")?;
    opt_instance_to_lua(lua, this.find_ancestor(|child| child.class == class_name))
}

fn find_first_ancestor_which_is_a(
    lua: &Lua,
    this: &Instance,
    args: LuaMultiValue,
) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    let class_name = lenient_name_arg(lua, &values, "FindFirstAncestorWhichIsA")?;
    opt_instance_to_lua(
        lua,
        this.find_ancestor(|child| class_is_a(child.class, &class_name).unwrap_or(false)),
    )
}

fn find_first_descendant(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    let name = strict_name_arg(&values, "FindFirstDescendant")?;
    opt_instance_to_lua(
        lua,
        find_child_recursive(this, &|child: &DomInstance| child.name == name),
    )
}

fn wait_for_child(lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<LuaMultiValue> {
    ensure_not_destroyed(this)?;
    let values = args.into_vec();
    let name = match multi_arg(&values, 0) {
        LuaValue::String(name) => name.to_string_lossy(),
        LuaValue::Nil => {
            return Err(LuaError::RuntimeError(
                "missing argument #1 to 'WaitForChild' (string expected)".to_string(),
            ));
        }
        _ => {
            return Err(LuaError::RuntimeError(
                "invalid argument #1 to 'WaitForChild' (string expected)".to_string(),
            ));
        }
    };
    let timeout = match multi_arg(&values, 1) {
        LuaValue::Nil => None,
        LuaValue::Number(n) => Some(n),
        LuaValue::Integer(i) => Some(i as f64),
        LuaValue::String(text) => match text.to_string_lossy().parse::<f64>() {
            Ok(seconds) => Some(seconds),
            Err(_) => {
                return Err(LuaError::RuntimeError(
                    "bad argument #2 to 'WaitForChild' (number expected, got string)"
                        .to_string(),
                ));
            }
        },
        other => {
            return Err(LuaError::RuntimeError(format!(
                "bad argument #2 to 'WaitForChild' (number expected, got {})",
                lua_type_name(&other)
            )));
        }
    };
    if let Some(timeout) = timeout
        && timeout < 0.0
    {
        return Err(LuaError::RuntimeError(
            "illegal argument #2 (timeOut must be greater than 0)".to_string(),
        ));
    }

    // NOTE: A Rust callback cannot yield the calling Luau thread, so this
    // polls on a short sleep instead of parking the thread like the engine
    // does. Script threads run on multiple OS threads in Sol, so a child
    // parented by another thread is still observed.
    let start = std::time::Instant::now();
    let mut warned = false;
    loop {
        if this.is_destroyed() {
            return Ok(LuaMultiValue::from_vec(vec![LuaValue::Nil]));
        }
        if let Some(child) = this.find_child(|candidate| candidate.name == name) {
            return Ok(LuaMultiValue::from_vec(vec![instance_value(lua, child)]));
        }
        let elapsed = start.elapsed().as_secs_f64();
        // The engine warns once after five seconds without a timeout, then
        // keeps waiting.
        if timeout.is_none() && !warned && elapsed >= 5.0 {
            warned = true;
            if let Some(warn) = lua.globals().get::<Option<LuaFunction>>("warn")? {
                let full_name = this.get_full_name();
                let _ = warn.call::<()>(format!(
                    "Infinite yield possible on '{full_name}:WaitForChild(\"{name}\")'"
                ));
            }
        }
        if let Some(timeout) = timeout
            && (timeout <= 0.0 || elapsed >= timeout)
        {
            return Ok(LuaMultiValue::from_vec(vec![LuaValue::Nil]));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn is_a_method(_lua: &Lua, this: &Instance, args: LuaMultiValue) -> LuaResult<bool> {
    let values = args.into_vec();
    let class_name = cast_string_arg(&multi_arg(&values, 0))?;
    Ok(class_is_a(this.class_name, &class_name).unwrap_or(false))
}

fn is_descendant_of_method(
    _lua: &Lua,
    this: &Instance,
    instance: LuaUserDataRef<Instance>,
) -> LuaResult<bool> {
    // A destroyed instance is detached, so it is a descendant of nothing.
    if this.is_destroyed() {
        return Ok(false);
    }
    // Same-dom guard as IsAncestorOf: referents are only unique within
    // their own dom.
    if instance.dom_id != this.dom_id {
        return Ok(false);
    }
    Ok(this
        .find_ancestor(|ancestor| ancestor.referent() == instance.dom_ref)
        .is_some())
}

fn remove_method(lua: &Lua, this: &Instance, (): ()) -> LuaResult<()> {
    ensure_not_destroyed(this)?;
    set_parent_lua(lua, *this, None)
}

fn reset_property_to_default(lua: &Lua, this: &Instance, prop_name: &str) -> LuaResult<()> {
    if prop_name == "Name" {
        let class_name = this.get_class_name().to_string();
        if this.get_name() != class_name {
            this.set_name(class_name);
            signals::fire_property_changed(lua, *this, "Name");
        }
        return Ok(());
    }

    let Some(info) = find_property_info(this.class_name, prop_name) else {
        return Err(LuaError::RuntimeError(format!(
            "'{prop_name}' is not a valid property of {}",
            this.get_class_name()
        )));
    };

    // Already at the default (nothing stored): resetting again is a no-op
    // and fires nothing.
    let Some(stored) = this.get_property(prop_name) else {
        return Ok(());
    };
    this.remove_property(prop_name);

    let changed = if let Some(default) = info.enum_default {
        match &stored {
            DomValue::Enum(value) => value.to_u32() != default,
            DomValue::EnumItem(item) => item.value != default,
            _ => true,
        }
    } else if let Some(default) = info.value_default {
        stored != *default
    } else {
        true
    };
    if changed {
        signals::fire_property_changed(lua, *this, prop_name);
    }
    Ok(())
}

pub(crate) fn ensure_not_destroyed(inst: &Instance) -> LuaResult<()> {
    if inst.is_destroyed() {
        Err(LuaError::RuntimeError(
            "Instance has been destroyed".to_string(),
        ))
    } else {
        Ok(())
    }
}

/// The engine's message for an unknown instance member: it names the member,
/// the class, and the quoted instance name (e.g. `Foo is not a valid member of
/// Part "Part"`).
fn invalid_member_error(inst: &Instance, member: &str) -> LuaError {
    LuaError::RuntimeError(format!(
        "{member} is not a valid member of {} \"{}\"",
        inst.get_class_name(),
        inst.get_name()
    ))
}

/*
    Gets a property value for an instance.

    Getting a value does the following:

    1. Check if it is a special property like "ClassName", "Name" or "Parent"
    2. Check if a property exists for the wanted name
        2a. Get an existing instance property OR
        2b. Get a property from a known default value
    3. Get a property or method implemented using implementProperty / implementMethod
    4. Get a current child of the instance
    5. No valid property or instance found, throw error
*/
fn instance_property_get(
    lua: &Lua,
    this: Instance,
    this_ud: &LuaAnyUserData,
    prop_name: &str,
) -> LuaResult<LuaValue> {
    match prop_name {
        "ClassName" => return this.get_class_name().into_lua(lua),
        "Parent" => {
            return opt_instance_to_lua(lua, this.get_parent());
        }
        // `Destroyed` is a read-only flag, not a reflected property: answered
        // before the dom lookup that fails for destroyed instances.
        "Destroyed" => return Ok(LuaValue::Boolean(this.is_destroyed())),
        _ => {}
    }

    // Events stay accessible on destroyed instances (connecting to them is
    // harmless and simply never fires), mirroring the engine.
    // `changed` is the deprecated lowercase alias of `Changed` on ValueBase
    // classes - both resolve to the same interned signal.
    if prop_name == "changed" && this.is_a("ValueBase") {
        return signals::get_signal(lua, this, "event:Changed", "Changed");
    }
    if let Some(result) = signals::event_signal(lua, this, prop_name) {
        return result;
    }

    if prop_name == "Name" {
        // A destroyed instance is only detached, so its name stays readable.
        if this.is_destroyed() {
            return destroyed_name(lua, this).into_lua(lua);
        }
        return effective_instance_name(&this).into_lua(lua);
    }

    ensure_not_destroyed(&this)?;

    if prop_name == "archivable" {
        return Ok(LuaValue::Boolean(instance_archivable(&this)));
    }

    if let Some(result) = class_property_get(lua, &this, prop_name) {
        return result;
    }

    if let Some(info) = find_property_info(this.class_name, prop_name) {
        if let Some(prop) = this.get_property(prop_name) {
            if let DomValue::Enum(enum_value) = prop {
                let enum_name = info.enum_name.ok_or_else(|| {
                    LuaError::RuntimeError(format!(
                        "Failed to get property '{prop_name}' - encountered unknown enum",
                    ))
                })?;
                let enum_item = EnumItem::from_enum_name_and_value(&enum_name, enum_value.to_u32())
                    .ok_or_else(|| {
                        LuaError::RuntimeError(format!(
                            "Failed to get property '{}' - Enum.{} does not contain numeric value {}",
                            prop_name, enum_name, enum_value.to_u32()
                        ))
                    })?;
                enum_item_to_lua(lua, enum_item)
            } else if let DomValue::Ref(referent) = prop {
                // Must use the helper instead of dom_value_to_lua to preserve stable identity
                opt_instance_to_lua(lua, Instance::new_opt(this.dom_id, referent))
            } else {
                Ok(LuaValue::dom_value_to_lua(lua, &prop)?)
            }
        } else if let Some(prop) = migration::get(&this, &info) {
            Ok(LuaValue::dom_value_to_lua(lua, &prop)?)
        } else if let (Some(enum_name), Some(enum_value)) = (info.enum_name, info.enum_default) {
            let enum_item = EnumItem::from_enum_name_and_value(&enum_name, enum_value)
                .ok_or_else(|| {
                    LuaError::RuntimeError(format!(
                        "Failed to get property '{prop_name}' - Enum.{enum_name} does not contain numeric value {enum_value}",
                    ))
                })?;
            enum_item_to_lua(lua, enum_item)
        } else if let Some(prop_default) = info.value_default {
            Ok(LuaValue::dom_value_to_lua(lua, prop_default)?)
        } else if info.value_type.is_some() {
            if info.value_type == Some(DomType::Ref) {
                Ok(LuaValue::Nil)
            } else {
                Err(LuaError::RuntimeError(format!(
                    "Failed to get property '{prop_name}' - missing default value",
                )))
            }
        } else {
            Err(LuaError::RuntimeError(format!(
                "Failed to get property '{prop_name}' - malformed property info",
            )))
        }
    } else if let Some(getter) = InstanceRegistry::find_property_getter(lua, &this, prop_name) {
        // The canonical userdata is passed - no borrow is held at this point,
        // so the callback may freely call methods on it.
        getter.call(this_ud.clone())
    } else if let Some(method) = InstanceRegistry::find_method(lua, &this, prop_name) {
        Ok(LuaValue::Function(method))
    } else if let Some(inst) = this.find_child(|inst| inst.name.as_str() == prop_name) {
        instance_to_lua(lua, inst)
    } else {
        Err(invalid_member_error(&this, prop_name))
    }
}

/*
    Sets a property value for an instance.

    Setting a value does the following:

    1. Check if it is a special property like "ClassName", "Name" or "Parent"
    2. Check if a property exists for the wanted name
        2a. Set a strict enum from a given EnumItem OR
        2b. Set a normal property from a given value
*/
fn instance_property_set(
    lua: &Lua,
    this: Instance,
    this_ud: &LuaAnyUserData,
    prop_name: &str,
    prop_value: LuaValue,
) -> LuaResult<()> {
    // These stay meaningful on a destroyed instance: Destroyed is read only,
    // the name lives in a side cache, and the engine reports a locked Parent
    // instead of a dead instance.
    match prop_name {
        "Destroyed" => {
            return Err(LuaError::RuntimeError(
                "Unable to assign property Destroyed. Property is read only".to_string(),
            ));
        }
        "Parent" if this.is_destroyed() => {
            return Err(LuaError::RuntimeError(format!(
                "The Parent property of {} is locked",
                destroyed_name(lua, this)
            )));
        }
        "Name" if this.is_destroyed() => {
            return set_destroyed_name(lua, this, prop_value);
        }
        _ => {}
    }
    ensure_not_destroyed(&this)?;

    match prop_name {
        "ClassName" => return read_only_property("ClassName"),
        "Name" => {
            let name = match &prop_value {
                LuaValue::String(name) => name.to_string_lossy().to_owned(),
                LuaValue::Number(number) => format_luau_number(*number),
                LuaValue::Integer(integer) => integer.to_string(),
                other => return Err(assign_expected("Name", "string", other)),
            };
            let changed = this.get_name() != name;
            this.set_name(name);
            if changed {
                signals::fire_property_changed(lua, this, "Name");
            }
            return Ok(());
        }
        "archivable" | "Archivable" => {
            let archivable = lua_truthy(&prop_value);
            let changed = instance_archivable(&this) != archivable;
            this.set_property("Archivable", DomValue::Bool(archivable));
            if changed {
                signals::fire_property_changed(lua, this, "Archivable");
            }
            return Ok(());
        }
        "Parent" => {
            // The engine reports Parent assignment errors with its own
            // argument position (#3, after self and the property name).
            let parent_inst = match prop_value {
                LuaValue::Nil => None,
                LuaValue::UserData(parent) => match parent.borrow::<Instance>() {
                    // Copy the Instance out and drop the borrow on the parent
                    // userdata, so the cache re-key below can borrow freely.
                    Ok(parent) => Some(*parent),
                    Err(_) => {
                        return Err(LuaError::RuntimeError(
                            "bad argument #3 to 'Parent' (Instance expected, got userdata)"
                                .to_string(),
                        ));
                    }
                },
                other => {
                    return Err(LuaError::RuntimeError(format!(
                        "bad argument #3 to 'Parent' (Instance expected, got {})",
                        lua_type_name(&other)
                    )));
                }
            };

            set_parent_lua(lua, this, parent_inst)?;
            return Ok(());
        }
        _ => {}
    }

    if let Some(result) = class_property_set(lua, &this, prop_name, &prop_value) {
        return result;
    }

    // Read-only enforcement for every property the reflection database
    // declares as such (Mass, ExtentsSize, AssemblyRootPart, ...). It runs
    // before type conversion, like the engine, so even a wrong-typed value
    // reports the read-only error.
    if property_is_read_only(&this, prop_name) {
        return read_only_property(prop_name);
    }

    if let Some(info) = find_property_info(this.class_name, prop_name) {
        if let Some(enum_name) = info.enum_name {
            let item = match &prop_value {
                // Enum properties accept the item's exact name as a string.
                LuaValue::String(name) => {
                    let name = name.to_string_lossy();
                    EnumItem::from_enum_name_and_name(&enum_name, &name).ok_or_else(|| {
                        LuaError::RuntimeError(format!(
                            "Unable to assign property {prop_name}. Invalid value \"{name}\" for enum {enum_name}"
                        ))
                    })?
                }
                LuaValue::UserData(ud) => match ud.borrow::<EnumItem>() {
                    Ok(item) => (*item).clone(),
                    Err(_) => {
                        return Err(assign_expected(prop_name, "EnumItem", &prop_value));
                    }
                },
                other => return Err(assign_expected(prop_name, "EnumItem", other)),
            };
            if item.parent.desc.name != enum_name.as_ref() {
                return Err(LuaError::RuntimeError(format!(
                    "EnumItem of type {enum_name} expected, got an EnumItem of type {}",
                    item.parent.desc.name
                )));
            }
            let item_value = item.value;
            let old_value = match this.get_property(prop_name) {
                Some(DomValue::Enum(value)) => Some(value.to_u32()),
                Some(DomValue::EnumItem(item)) => Some(item.value),
                _ => info.enum_default,
            };
            if old_value == Some(item_value) {
                return Ok(());
            }
            this.set_property(prop_name, DomValue::EnumItem(item.into()));
            signals::fire_property_changed(lua, this, prop_name);
            Ok(())
        } else if let Some(dom_type) = info.value_type {
            let dom_value = cast_property_value(lua, prop_name, dom_type, &prop_value)?;
            if let Some(property_migration) = info.migration {
                migration::set(&this, prop_name, property_migration, dom_value)?;
                signals::fire_property_changed(lua, this, prop_name);
                Ok(())
            } else if effective_value_eq(&this, prop_name, &dom_value, || info.value_default) {
                // Same-value assignment is a no-op in Roblox: no
                // write and no Changed signal. The comparison is
                // against the effective value, stored or default.
                Ok(())
            } else {
                this.set_property(prop_name, dom_value);
                // The Changed argument only carries the value for
                // ValueBase.Value, which the class-specific path above
                // already handles; here it is always the property name.
                fire_property_changed(lua, this, prop_name, None);
                Ok(())
            }
        } else {
            Err(LuaError::RuntimeError(format!(
                "Failed to set property '{prop_name}' - malformed property info",
            )))
        }
    } else if let Some(setter) = InstanceRegistry::find_property_setter(lua, &this, prop_name) {
        setter.call((this_ud.clone(), prop_value))
    } else {
        Err(invalid_member_error(&this, prop_name))
    }
}
