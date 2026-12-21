use core::fmt;

use mlua::prelude::*;
use rbx_dom_weak::types::NumberSequenceKeypoint as DomNumberSequenceKeypoint;

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::super::*;
use super::number_sequence::format_f32_g;

/**
    An implementation of the [NumberSequenceKeypoint](https://create.roblox.com/docs/reference/engine/datatypes/NumberSequenceKeypoint) Roblox datatype.

    This implements all documented properties, methods & constructors of the `NumberSequenceKeypoint` class as of November 2026.
*/
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberSequenceKeypoint {
    pub(crate) time: f32,
    pub(crate) value: f32,
    pub(crate) envelope: f32,
}

impl LuaExportsTable for NumberSequenceKeypoint {
    const EXPORT_NAME: &'static str = "NumberSequenceKeypoint";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let number_sequence_keypoint_new =
            |_: &Lua, (time, value, envelope): (f32, f32, Option<f32>)| {
                // The engine validates with a C++ range check: NaN compares
                // false and is let through, same as `time < 0 || time > 1`.
                if time < 0.0 || time > 1.0 {
                    return Err(LuaError::RuntimeError(
                        "Keypoint time must be in range [0, 1]".to_string(),
                    ));
                }
                let envelope = envelope.unwrap_or_default();
                if envelope < 0.0 {
                    return Err(LuaError::RuntimeError(
                        "Keypoint envelope must be >= 0".to_string(),
                    ));
                }
                Ok(NumberSequenceKeypoint {
                    time,
                    value,
                    envelope,
                })
            };

        TableBuilder::new(lua)?
            .with_function("new", number_sequence_keypoint_new)?
            .build_readonly()
    }
}

impl LuaUserData for NumberSequenceKeypoint {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Time", |_, this| Ok(this.time));
        fields.add_field_method_get("Value", |_, this| Ok(this.value));
        fields.add_field_method_get("Envelope", |_, this| Ok(this.envelope));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for NumberSequenceKeypoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Roblox prints keypoints as `"<time> <value> <envelope> "`, each
        // field through printf %g.
        write!(
            f,
            "{} {} {} ",
            format_f32_g(self.time, 6),
            format_f32_g(self.value, 6),
            format_f32_g(self.envelope, 6)
        )
    }
}

impl From<DomNumberSequenceKeypoint> for NumberSequenceKeypoint {
    fn from(v: DomNumberSequenceKeypoint) -> Self {
        Self {
            time: v.time,
            value: v.value,
            envelope: v.envelope,
        }
    }
}

impl From<NumberSequenceKeypoint> for DomNumberSequenceKeypoint {
    fn from(v: NumberSequenceKeypoint) -> Self {
        Self {
            time: v.time,
            value: v.value,
            envelope: v.envelope,
        }
    }
}
