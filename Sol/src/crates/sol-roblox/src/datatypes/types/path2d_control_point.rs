use core::fmt;

use mlua::prelude::*;

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::{super::*, UDim, UDim2};

/**
    An implementation of the [Path2DControlPoint](https://create.roblox.com/docs/reference/engine/datatypes/Path2DControlPoint) Roblox datatype.

    This implements all documented properties, methods & constructors of the `Path2DControlPoint` class as of December 2026.
*/
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Path2DControlPoint {
    pub(crate) position: UDim2,
    pub(crate) left_tangent: UDim2,
    pub(crate) right_tangent: UDim2,
}

impl Path2DControlPoint {
    fn zero() -> UDim2 {
        UDim2 {
            x: UDim::new(0.0, 0),
            y: UDim::new(0.0, 0),
        }
    }
}

impl LuaExportsTable for Path2DControlPoint {
    const EXPORT_NAME: &'static str = "Path2DControlPoint";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let path2d_control_point_new = |lua: &Lua, args: LuaMultiValue| {
            match args.len() {
                0 => Ok(Path2DControlPoint {
                    position: Path2DControlPoint::zero(),
                    left_tangent: Path2DControlPoint::zero(),
                    right_tangent: Path2DControlPoint::zero(),
                }),
                1 => {
                    let position =
                        *LuaUserDataRef::<UDim2>::from_lua(args[0].clone(), lua)?;
                    // UNPINNED: with no explicit tangents the handles collapse
                    // onto the anchor, the neutral straight-line control point.
                    Ok(Path2DControlPoint {
                        position,
                        left_tangent: position,
                        right_tangent: position,
                    })
                }
                3 => Ok(Path2DControlPoint {
                    position: *LuaUserDataRef::<UDim2>::from_lua(args[0].clone(), lua)?,
                    left_tangent: *LuaUserDataRef::<UDim2>::from_lua(args[1].clone(), lua)?,
                    right_tangent: *LuaUserDataRef::<UDim2>::from_lua(args[2].clone(), lua)?,
                }),
                _ => Err(LuaError::RuntimeError(
                    "Trying to create a Path2DControlPoint with wrong number of arguments"
                        .to_string(),
                )),
            }
        };

        TableBuilder::new(lua)?
            .with_function("new", path2d_control_point_new)?
            .build_readonly()
    }
}

impl LuaUserData for Path2DControlPoint {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Position", |_, this| Ok(this.position));
        fields.add_field_method_get("LeftTangent", |_, this| Ok(this.left_tangent));
        fields.add_field_method_get("RightTangent", |_, this| Ok(this.right_tangent));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for Path2DControlPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The three field labels are pinned by string literals in the client
        // binary; the closing brace is assumed to be the shared " }".
        write!(
            f,
            "Path2DControlPoint {{ Position = {}, LeftTangent = {}, RightTangent = {} }}",
            self.position, self.left_tangent, self.right_tangent
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn udim2(scale_x: f32, offset_x: i32, scale_y: f32, offset_y: i32) -> UDim2 {
        UDim2 {
            x: UDim::new(scale_x, offset_x),
            y: UDim::new(scale_y, offset_y),
        }
    }

    #[test]
    fn equality_is_by_value() {
        let a = Path2DControlPoint {
            position: udim2(0.5, 10, 0.25, 20),
            left_tangent: udim2(0.0, 0, 0.0, 0),
            right_tangent: udim2(1.0, 0, 1.0, 0),
        };
        let b = Path2DControlPoint {
            position: udim2(0.5, 10, 0.25, 20),
            left_tangent: udim2(0.0, 0, 0.0, 0),
            right_tangent: udim2(1.0, 0, 1.0, 0),
        };
        assert_eq!(a, b);
        assert_ne!(a, Path2DControlPoint { position: udim2(0.0, 0, 0.0, 0), ..b });
    }

    #[test]
    fn display_is_stable() {
        let p = Path2DControlPoint {
            position: udim2(0.5, 10, 0.25, 20),
            left_tangent: udim2(0.0, 1, 0.0, 2),
            right_tangent: udim2(1.0, 3, 1.0, 4),
        };
        assert_eq!(
            p.to_string(),
            "Path2DControlPoint { Position = {0.5, 10}, {0.25, 20}, LeftTangent = {0, 1}, {0, 2}, RightTangent = {1, 3}, {1, 4} }"
        );
    }
}
