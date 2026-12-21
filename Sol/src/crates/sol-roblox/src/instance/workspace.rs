use mlua::prelude::*;

use rbx_dom_weak::types::Variant as DomValue;

use crate::shared::classes::{
    add_class_restricted_getter, add_class_restricted_method, add_class_restricted_setter,
    get_or_create_property_ref_instance,
};

use super::Instance;

pub const CLASS_NAME: &str = "Workspace";

pub fn add_fields<F: LuaUserDataFields<Instance>>(f: &mut F) {
    add_class_restricted_getter(f, CLASS_NAME, "Terrain", workspace_get_terrain);
    add_class_restricted_setter(f, CLASS_NAME, "Terrain", workspace_set_terrain);
    add_class_restricted_getter(f, CLASS_NAME, "CurrentCamera", workspace_get_camera);
}

pub fn add_methods<M: LuaUserDataMethods<Instance>>(methods: &mut M) {
    add_class_restricted_method(methods, "Terrain", "Clear", terrain_clear);
    add_class_restricted_method(methods, "Terrain", "CountCells", terrain_count_cells);
}

/**
    Get the terrain parented under this workspace, or create it if it doesn't exist.

    ### See Also
    * [`Terrain`](https://create.roblox.com/docs/reference/engine/classes/Workspace#Terrain)
      on the Roblox Developer Hub
*/
fn workspace_get_terrain(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    get_or_create_property_ref_instance(lua, this, "Terrain", "Terrain")
}

/**
    Terrain is a read-only property: the engine only exposes the Terrain
    singleton through it, never accepts a replacement.
*/
fn workspace_set_terrain(_lua: &Lua, _this: &Instance, _value: LuaValue) -> LuaResult<()> {
    Err(LuaError::RuntimeError(
        "Unable to assign property Terrain. Property is read only".to_string(),
    ))
}

/**
    Get the camera parented under this workspace, or create it if it doesn't exist.

    ### See Also
    * [`CurrentCamera`](https://create.roblox.com/docs/reference/engine/classes/Workspace#CurrentCamera)
      on the Roblox Developer Hub
*/
fn workspace_get_camera(lua: &Lua, this: &Instance) -> LuaResult<LuaValue> {
    // An explicitly cleared CurrentCamera stays nil: the engine treats it as
    // an ordinary nullable reference and only creates the camera when the
    // property was never assigned.
    if let Some(DomValue::Ref(referent)) = this.get_property("CurrentCamera")
        && referent.is_none()
    {
        return Ok(LuaValue::Nil);
    }
    get_or_create_property_ref_instance(lua, this, "CurrentCamera", "Camera")
}

/**
    Clears all terrain voxels.

    Sol stores no voxel data for Terrain - it is an empty region by
    construction - so clearing is a validated no-op.

    ### See Also
    * [`Clear`](https://create.roblox.com/docs/reference/engine/classes/Terrain#Clear)
      on the Roblox Developer Hub
*/
fn terrain_clear(_lua: &Lua, _this: &Instance, (): ()) -> LuaResult<()> {
    Ok(())
}

/**
    Counts the non-empty terrain cells.

    Sol stores no voxel data, so every cell is empty and the count is
    always zero - the truthful answer for an empty terrain region.

    ### See Also
    * [`CountCells`](https://create.roblox.com/docs/reference/engine/classes/Terrain#CountCells)
      on the Roblox Developer Hub
*/
fn terrain_count_cells(_lua: &Lua, _this: &Instance, (): ()) -> LuaResult<f64> {
    Ok(0.0)
}
