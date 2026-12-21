use core::fmt;

use glam::{Mat4, Vec3};
use mlua::prelude::*;
use rbx_dom_weak::types::Region3 as DomRegion3;

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::{super::*, CFrame, Vector3};

/**
    An implementation of the [Region3](https://create.roblox.com/docs/reference/engine/datatypes/Region3)
    Roblox datatype, backed by [`glam::Vec3`].

    This implements all documented properties, methods & constructors of the Region3 class as of November 2026.
*/
#[derive(Debug, Clone, Copy)]
pub struct Region3 {
    pub(crate) min: Vec3,
    pub(crate) max: Vec3,
    // Set when built from a CFrame and size: the engine gives those two back
    // verbatim instead of recomputing them from the corners.
    pub(crate) cframe: Option<Mat4>,
    pub(crate) size: Option<Vec3>,
}

// Equality is on the corners only - a verbatim CFrame/size is a view of the
// same volume, not part of the value.
impl PartialEq for Region3 {
    fn eq(&self, other: &Self) -> bool {
        self.min == other.min && self.max == other.max
    }
}

impl Region3 {
    fn from_min_max(min: Vec3, max: Vec3) -> Self {
        Self {
            min,
            max,
            cframe: None,
            size: None,
        }
    }

    fn from_cframe_size(cframe: Mat4, size: Vec3) -> Self {
        let center = cframe.w_axis.truncate();
        let half = size * 0.5;
        Self {
            min: center - half,
            max: center + half,
            cframe: Some(cframe),
            size: Some(size),
        }
    }

    fn center_cframe(&self) -> Mat4 {
        match self.cframe {
            // Roblox stores the center as `(min + max) * 0.5` per component
            // when the region comes from corners.
            None => Mat4::from_translation((self.min + self.max) * 0.5),
            Some(cframe) => cframe,
        }
    }

    fn size(&self) -> Vec3 {
        self.size.unwrap_or(self.max - self.min)
    }
}

impl LuaExportsTable for Region3 {
    const EXPORT_NAME: &'static str = "Region3";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        // Region3.new(CFrame, size) and Region3.new(min, max) share the same
        // two-argument shape; dispatch on the first argument's type.
        let region3_new = |lua: &Lua, args: LuaMultiValue| {
            if let Ok((cframe, size)) =
                <(LuaUserDataRef<CFrame>, LuaUserDataRef<Vector3>)>::from_lua_multi(
                    args.clone(),
                    lua,
                )
            {
                Ok(Region3::from_cframe_size(cframe.0, size.0))
            } else if let Ok((min, max)) = <(
                Option<LuaUserDataRef<Vector3>>,
                Option<LuaUserDataRef<Vector3>>,
            )>::from_lua_multi(args, lua)
            {
                // Missing corners default to Vector3.zero, matching the
                // engine constructor (min: Vector3 = zero, max: ...).
                Ok(Region3::from_min_max(
                    min.map_or(Vec3::ZERO, |v| (*v).0),
                    max.map_or(Vec3::ZERO, |v| (*v).0),
                ))
            } else {
                // FUTURE: Better error message here using given arg types
                Err(LuaError::RuntimeError(
                    "Invalid arguments to constructor".to_string(),
                ))
            }
        };

        TableBuilder::new(lua)?
            .with_function("new", region3_new)?
            .build_readonly()
    }
}

impl LuaUserData for Region3 {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("CFrame", |_, this| Ok(CFrame(this.center_cframe())));
        fields.add_field_method_get("Size", |_, this| Ok(Vector3(this.size())));
        // `Min`/`Max` are not members of Region3 in Roblox and must error.
        fields.add_field_method_get("Min", |_, _| {
            Err::<LuaValue, LuaError>(LuaError::RuntimeError(
                "Min is not a valid member of Region3".to_string(),
            ))
        });
        fields.add_field_method_get("Max", |_, _| {
            Err::<LuaValue, LuaError>(LuaError::RuntimeError(
                "Max is not a valid member of Region3".to_string(),
            ))
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Methods
        methods.add_method("ExpandToGrid", |_, this, resolution: f32| {
            Ok(Region3::from_min_max(
                (this.min / resolution).floor() * resolution,
                (this.max / resolution).ceil() * resolution,
            ))
        });
        // Metamethods
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for Region3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Roblox prints the stored CFrame and Size: "<cframe>; <size>".
        write!(
            f,
            "{}; {}",
            CFrame(self.center_cframe()),
            Vector3(self.size())
        )
    }
}

impl From<DomRegion3> for Region3 {
    fn from(v: DomRegion3) -> Self {
        Region3::from_min_max(Vector3::from(v.min).0, Vector3::from(v.max).0)
    }
}

impl From<Region3> for DomRegion3 {
    fn from(v: Region3) -> Self {
        DomRegion3 {
            min: Vector3(v.min).into(),
            max: Vector3(v.max).into(),
        }
    }
}
