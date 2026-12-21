use core::fmt;

use mlua::prelude::*;

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::{super::*, enum_item_to_lua, number_sequence::format_f32_g, CFrame, EnumItem};

/**
    An implementation of the [RotationCurveKey](https://create.roblox.com/docs/reference/engine/datatypes/RotationCurveKey) Roblox datatype.

    This implements all documented properties, methods & constructors of the `RotationCurveKey` class as of December 2026.
*/
#[derive(Debug, Clone, PartialEq)]
pub struct RotationCurveKey {
    pub(crate) time: f32,
    pub(crate) cframe: CFrame,
    pub(crate) interpolation: EnumItem,
    pub(crate) left_tangent: Option<f32>,
    pub(crate) right_tangent: Option<f32>,
}

impl LuaExportsTable for RotationCurveKey {
    const EXPORT_NAME: &'static str = "RotationCurveKey";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let rotation_curve_key_new = |lua: &Lua, args: LuaMultiValue| {
            let arg_count = args.len();
            if !(2..=3).contains(&arg_count) {
                return Err(LuaError::RuntimeError(
                    "RotationCurveKey.new expects 2 or 3 input arguments".to_string(),
                ));
            }
            let time = f32::from_lua(args[0].clone(), lua)?;
            let cframe = *LuaUserDataRef::<CFrame>::from_lua(args[1].clone(), lua)?;
            let interpolation = match args.get(2) {
                None | Some(LuaValue::Nil) => EnumItem::from_enum_name_and_name(
                    "KeyInterpolationMode",
                    "Cubic",
                )
                .expect("KeyInterpolationMode.Cubic must exist"),
                Some(arg) => {
                    let item = LuaUserDataRef::<EnumItem>::from_lua(arg.clone(), lua)?;
                    if item.parent.desc.name != "KeyInterpolationMode" {
                        return Err(LuaError::RuntimeError(format!(
                            "Expected Enum.KeyInterpolationMode, got Enum.{}",
                            item.parent.desc.name
                        )));
                    }
                    item.clone()
                }
            };
            Ok(RotationCurveKey {
                time,
                cframe,
                interpolation,
                left_tangent: None,
                right_tangent: None,
            })
        };

        TableBuilder::new(lua)?
            .with_function("new", rotation_curve_key_new)?
            .build_readonly()
    }
}

impl LuaUserData for RotationCurveKey {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Time", |_, this| Ok(this.time));
        fields.add_field_method_get("Value", |_, this| Ok(this.cframe));
        fields.add_field_method_get("Interpolation", |lua, this| {
            enum_item_to_lua(lua, this.interpolation.clone())
        });
        fields.add_field_method_get("LeftTangent", |_, this| Ok(this.left_tangent));
        fields.add_field_method_get("RightTangent", |_, this| Ok(this.right_tangent));
        fields.add_field_method_set("LeftTangent", |_, this, value: Option<f32>| {
            this.left_tangent = value;
            Ok(())
        });
        fields.add_field_method_set("RightTangent", |_, this, value: Option<f32>| {
            this.right_tangent = value;
            Ok(())
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for RotationCurveKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // UNPINNED: the engine format for curve keys could not be recovered
        // from the client binary; this follows the `TweenInfo` style.
        write!(
            f,
            "RotationCurveKey(Time:{} Value:{} Interpolation:{})",
            format_f32_g(self.time, 6),
            self.cframe,
            self.interpolation.name
        )
    }
}

#[cfg(test)]
mod tests {
    use glam::Mat4;

    use super::*;

    fn key(time: f32, interpolation: &str) -> RotationCurveKey {
        RotationCurveKey {
            time,
            cframe: CFrame(Mat4::IDENTITY),
            interpolation: EnumItem::from_enum_name_and_name(
                "KeyInterpolationMode",
                interpolation,
            )
            .expect("missing KeyInterpolationMode item"),
            left_tangent: None,
            right_tangent: None,
        }
    }

    #[test]
    fn fields_roundtrip() {
        let k = key(0.5, "Linear");
        assert_eq!(k.time, 0.5);
        assert_eq!(k.cframe, CFrame(Mat4::IDENTITY));
        assert_eq!(k.interpolation.name, "Linear");
    }

    #[test]
    fn equality_is_by_value() {
        assert_eq!(key(0.0, "Cubic"), key(0.0, "Cubic"));
        assert_ne!(key(0.0, "Cubic"), key(1.0, "Cubic"));
        assert_ne!(key(0.0, "Cubic"), key(0.0, "Linear"));
    }

    #[test]
    fn display_is_stable() {
        assert_eq!(
            key(0.0, "Cubic").to_string(),
            "RotationCurveKey(Time:0 Value:0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1 Interpolation:Cubic)"
        );
    }
}
