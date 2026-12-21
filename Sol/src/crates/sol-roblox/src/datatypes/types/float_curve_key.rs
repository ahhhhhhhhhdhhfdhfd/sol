use core::fmt;

use mlua::prelude::*;

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::{super::*, enum_item_to_lua, number_sequence::format_f32_g, EnumItem};

/**
    An implementation of the [FloatCurveKey](https://create.roblox.com/docs/reference/engine/datatypes/FloatCurveKey) Roblox datatype.

    This implements all documented properties, methods & constructors of the `FloatCurveKey` class as of December 2026.
*/
#[derive(Debug, Clone, PartialEq)]
pub struct FloatCurveKey {
    pub(crate) time: f32,
    pub(crate) value: f32,
    pub(crate) interpolation: EnumItem,
    pub(crate) left_tangent: Option<f32>,
    pub(crate) right_tangent: Option<f32>,
}

impl LuaExportsTable for FloatCurveKey {
    const EXPORT_NAME: &'static str = "FloatCurveKey";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let float_curve_key_new = |lua: &Lua, args: LuaMultiValue| {
            let arg_count = args.len();
            if !(2..=3).contains(&arg_count) {
                return Err(LuaError::RuntimeError(
                    "FloatCurveKey.new expects 2 or 3 input arguments".to_string(),
                ));
            }
            let time = f32::from_lua(args[0].clone(), lua)?;
            let value = f32::from_lua(args[1].clone(), lua)?;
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
            Ok(FloatCurveKey {
                time,
                value,
                interpolation,
                left_tangent: None,
                right_tangent: None,
            })
        };

        TableBuilder::new(lua)?
            .with_function("new", float_curve_key_new)?
            .build_readonly()
    }
}

impl LuaUserData for FloatCurveKey {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Time", |_, this| Ok(this.time));
        fields.add_field_method_get("Value", |_, this| Ok(this.value));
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
        // The engine registers these but they are FFlag-gated off in the
        // current build, and reading them raises this exact error.
        fields.add_field_method_get("LeftEffectiveTangent", |_, _this| {
            Err::<f32, LuaError>(LuaError::RuntimeError(
                "LeftEffectiveTangent is not enabled yet!".to_string(),
            ))
        });
        fields.add_field_method_get("RightEffectiveTangent", |_, _this| {
            Err::<f32, LuaError>(LuaError::RuntimeError(
                "RightEffectiveTangent is not enabled yet!".to_string(),
            ))
        });
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for FloatCurveKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // UNPINNED: the engine format for curve keys could not be recovered
        // from the client binary; this follows the `TweenInfo` style.
        write!(
            f,
            "FloatCurveKey(Time:{} Value:{} Interpolation:{})",
            format_f32_g(self.time, 6),
            format_f32_g(self.value, 6),
            self.interpolation.name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(time: f32, value: f32, interpolation: &str) -> FloatCurveKey {
        FloatCurveKey {
            time,
            value,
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
        let k = key(0.5, 1.25, "Linear");
        assert_eq!(k.time, 0.5);
        assert_eq!(k.value, 1.25);
        assert_eq!(k.interpolation.name, "Linear");
        assert_eq!(k.left_tangent, None);
        assert_eq!(k.right_tangent, None);
    }

    #[test]
    fn equality_is_by_value() {
        assert_eq!(key(0.0, 1.0, "Cubic"), key(0.0, 1.0, "Cubic"));
        assert_ne!(key(0.0, 1.0, "Cubic"), key(0.0, 2.0, "Cubic"));
        assert_ne!(key(0.0, 1.0, "Cubic"), key(0.0, 1.0, "Linear"));
    }

    #[test]
    fn display_is_stable() {
        assert_eq!(
            key(0.0, 1.0, "Cubic").to_string(),
            "FloatCurveKey(Time:0 Value:1 Interpolation:Cubic)"
        );
    }
}
