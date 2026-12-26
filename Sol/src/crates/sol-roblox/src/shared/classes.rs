use mlua::prelude::*;

use rbx_dom_weak::types::Variant as DomValue;

use crate::instance::{Instance, base, instance_error_display, instance_to_lua};

use super::instance::class_is_a;

/// The engine's `ClassName "Name"` spelling for a member error. A destroyed
/// instance's name comes from the destroy-time snapshot (the dom entry, and so
/// `Instance::get_name`, is gone).
fn member_error_display(lua: &Lua, this: &Instance) -> String {
    if this.is_destroyed() {
        base::destroyed_error_display(lua, this)
    } else {
        instance_error_display(this)
    }
}

/// The canonical userdata of a destroyed instance; the property snapshot is
/// keyed by it.
pub(crate) fn snapshot_userdata(lua: &Lua, this: &Instance) -> LuaResult<LuaAnyUserData> {
    match instance_to_lua(lua, *this)? {
        LuaValue::UserData(userdata) => Ok(userdata),
        _ => Err(LuaError::RuntimeError(
            "Instance has been destroyed".to_string(),
        )),
    }
}

pub(crate) fn add_class_restricted_getter<F: LuaUserDataFields<Instance>, R, G>(
    fields: &mut F,
    class_name: &'static str,
    field_name: &'static str,
    field_getter: G,
) where
    R: IntoLua,
    G: 'static + Fn(&Lua, &Instance) -> LuaResult<R>,
{
    fields.add_field_method_get(field_name, move |lua, this| {
        if !class_is_a(this.get_class_name(), class_name).unwrap_or(false) {
            return Err(LuaError::RuntimeError(format!(
                "{field_name} is not a valid member of {}",
                member_error_display(lua, this)
            )));
        }
        // A destroyed instance keeps answering its class-restricted
        // properties from the destroy-time snapshot (or the reflection
        // default), like every other property.
        if this.is_destroyed() {
            let userdata = snapshot_userdata(lua, this)?;
            return base::destroyed_property_get(lua, *this, &userdata, field_name)?.into_lua(lua);
        }
        field_getter(lua, this)?.into_lua(lua)
    });
}

#[allow(dead_code)]
pub(crate) fn add_class_restricted_setter<F: LuaUserDataFields<Instance>, A, G>(
    fields: &mut F,
    class_name: &'static str,
    field_name: &'static str,
    field_getter: G,
) where
    A: FromLua + IntoLua,
    G: 'static + Fn(&Lua, &Instance, A) -> LuaResult<()>,
{
    fields.add_field_method_set(field_name, move |lua, this, value: A| {
        if !class_is_a(this.get_class_name(), class_name).unwrap_or(false) {
            return Err(LuaError::RuntimeError(format!(
                "{field_name} is not a valid member of {}",
                member_error_display(lua, this)
            )));
        }
        // A destroyed instance writes the class-restricted property into its
        // snapshot through the same path as every other property.
        if this.is_destroyed() {
            let userdata = snapshot_userdata(lua, this)?;
            return base::destroyed_property_set(
                lua,
                *this,
                &userdata,
                field_name,
                value.into_lua(lua)?,
            );
        }
        field_getter(lua, this, value)
    });
}

pub(crate) fn add_class_restricted_method<M: LuaUserDataMethods<Instance>, A, R, F>(
    methods: &mut M,
    class_name: &'static str,
    method_name: &'static str,
    method: F,
) where
    A: FromLuaMulti,
    R: IntoLuaMulti,
    F: 'static + Fn(&Lua, &Instance, A) -> LuaResult<R>,
{
    methods.add_method(method_name, move |lua, this, args| {
        // Class first: a method the instance's class does not have is a member
        // error whether or not the instance was destroyed (the snapshot supplies
        // the name). A matching class on a destroyed instance can not run: the
        // dom entry the method works on is gone.
        if !class_is_a(this.get_class_name(), class_name).unwrap_or(false) {
            return Err(LuaError::RuntimeError(format!(
                "{method_name} is not a valid member of {}",
                member_error_display(lua, this)
            )));
        }
        if this.is_destroyed() {
            return Err(LuaError::RuntimeError(
                "Instance has been destroyed".to_string(),
            ));
        }
        method(lua, this, args)
    });
}

pub(crate) fn add_class_restricted_method_mut<M: LuaUserDataMethods<Instance>, A, R, F>(
    methods: &mut M,
    class_name: &'static str,
    method_name: &'static str,
    method: F,
) where
    A: FromLuaMulti,
    R: IntoLuaMulti,
    F: 'static + Fn(&Lua, &mut Instance, A) -> LuaResult<R>,
{
    methods.add_method_mut(method_name, move |lua, this, args| {
        // Class first: a method the instance's class does not have is a member
        // error whether or not the instance was destroyed (the snapshot supplies
        // the name). A matching class on a destroyed instance can not run: the
        // dom entry the method works on is gone.
        if !class_is_a(this.get_class_name(), class_name).unwrap_or(false) {
            return Err(LuaError::RuntimeError(format!(
                "{method_name} is not a valid member of {}",
                member_error_display(lua, this)
            )));
        }
        if this.is_destroyed() {
            return Err(LuaError::RuntimeError(
                "Instance has been destroyed".to_string(),
            ));
        }
        method(lua, this, args)
    });
}

/**
    Gets or creates the instance child with the given reference prop name and class name.

    Note that the class name here must be an exact match, it is not checked using `IsA`.

    The instance may be in one of several states but this function will guarantee that the
    property reference is correct and that the instance exists after it has been called:

    1. Instance exists as property ref - just return it
    2. Instance exists under workspace but not as a property ref - save it and return it
    3. Instance does not exist - create it, save it, then return it
*/
pub(crate) fn get_or_create_property_ref_instance(
    lua: &Lua,
    this: &Instance,
    prop_name: &'static str,
    class_name: &'static str,
) -> LuaResult<LuaValue> {
    let inst = if let Some(DomValue::Ref(inst_ref)) = this.get_property(prop_name)
        && let Some(inst) = Instance::new_opt(this.dom_id, inst_ref)
        // A stored ref of the wrong class (e.g. assigned through the
        // generic Ref-typed property path) must not be handed out as the
        // Workspace/Terrain/Camera; fall through to find-or-create instead
        && class_is_a(inst.get_class_name(), class_name).unwrap_or(false)
    {
        inst
    } else if let Some(inst) = this.find_child(|child| child.class == class_name) {
        this.set_property(prop_name, DomValue::Ref(inst.dom_ref));
        inst
    } else {
        // Create the child directly inside this instance's dom so that
        // parenting it below stays within the dom (no cross-dom transfer).
        let inst = Instance::new_in_dom(this.dom_id, class_name);
        inst.set_parent(Some(*this));
        this.set_property(prop_name, DomValue::Ref(inst.dom_ref));
        inst
    };
    instance_to_lua(lua, inst)
}
