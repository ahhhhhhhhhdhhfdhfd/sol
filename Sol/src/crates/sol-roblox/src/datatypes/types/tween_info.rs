use core::fmt;

use mlua::prelude::*;

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::{super::*, enum_item_to_lua, number_sequence::format_f32_g, EnumItem};

/**
    An implementation of the [TweenInfo](https://create.roblox.com/docs/reference/engine/datatypes/TweenInfo) Roblox datatype.

    This implements all documented properties, methods & constructors of the `TweenInfo` class as of December 2026.
*/
#[derive(Debug, Clone, PartialEq)]
pub struct TweenInfo {
    pub(crate) time: f32,
    pub(crate) easing_style: EnumItem,
    pub(crate) easing_direction: EnumItem,
    pub(crate) repeat_count: f32,
    pub(crate) reverses: bool,
    pub(crate) delay_time: f32,
}

impl LuaExportsTable for TweenInfo {
    const EXPORT_NAME: &'static str = "TweenInfo";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let tween_info_new = |_: &Lua, (time, easing_style, easing_direction, repeat_count, reverses, delay_time): (
            Option<f32>,
            Option<LuaUserDataRef<EnumItem>>,
            Option<LuaUserDataRef<EnumItem>>,
            Option<f32>,
            Option<bool>,
            Option<f32>,
        )| {
            let easing_style = match easing_style {
                None => EnumItem::from_enum_name_and_name("EasingStyle", "Quad")
                    .expect("EasingStyle.Quad must exist"),
                Some(item) => {
                    if item.parent.desc.name != "EasingStyle" {
                        return Err(LuaError::RuntimeError(
                            "TweenInfo.new second argument expects Enum.EasingStyle input"
                                .to_string(),
                        ));
                    }
                    if item.name == "Spring" || item.name == "Bezier" {
                        return Err(LuaError::RuntimeError(
                            "TweenInfo.new does not support Enum.EasingStyle.Spring or Enum.EasingStyle.Bezier"
                                .to_string(),
                        ));
                    }
                    item.clone()
                }
            };
            let easing_direction = match easing_direction {
                None => EnumItem::from_enum_name_and_name("EasingDirection", "Out")
                    .expect("EasingDirection.Out must exist"),
                Some(item) => {
                    if item.parent.desc.name != "EasingDirection" {
                        return Err(LuaError::RuntimeError(
                            "TweenInfo.new third argument expects Enum.EasingDirection input"
                                .to_string(),
                        ));
                    }
                    item.clone()
                }
            };
            Ok(TweenInfo {
                time: time.unwrap_or(1.0),
                easing_style,
                easing_direction,
                repeat_count: repeat_count.unwrap_or_default(),
                reverses: reverses.unwrap_or_default(),
                delay_time: delay_time.unwrap_or_default(),
            })
        };

        TableBuilder::new(lua)?
            .with_function("new", tween_info_new)?
            .build_readonly()
    }
}

impl LuaUserData for TweenInfo {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Time", |_, this| Ok(this.time));
        fields.add_field_method_get("EasingStyle", |lua, this| {
            enum_item_to_lua(lua, this.easing_style.clone())
        });
        fields.add_field_method_get("EasingDirection", |lua, this| {
            enum_item_to_lua(lua, this.easing_direction.clone())
        });
        fields.add_field_method_get("RepeatCount", |_, this| Ok(this.repeat_count));
        fields.add_field_method_get("Reverses", |_, this| Ok(this.reverses));
        fields.add_field_method_get("DelayTime", |_, this| Ok(this.delay_time));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for TweenInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Pinned by the engine's API-history default notation:
        // `TweenInfo(Time:1 DelayTime:0 RepeatCount:0 Reverses:False
        // EasingDirection:Out EasingStyle:Quad)`.
        write!(
            f,
            "TweenInfo(Time:{} DelayTime:{} RepeatCount:{} Reverses:{} EasingDirection:{} EasingStyle:{})",
            format_f32_g(self.time, 6),
            format_f32_g(self.delay_time, 6),
            format_f32_g(self.repeat_count, 6),
            if self.reverses { "True" } else { "False" },
            self.easing_direction.name,
            self.easing_style.name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_tween_info() -> TweenInfo {
        TweenInfo {
            time: 1.0,
            easing_style: EnumItem::from_enum_name_and_name("EasingStyle", "Quad")
                .expect("missing EasingStyle item"),
            easing_direction: EnumItem::from_enum_name_and_name("EasingDirection", "Out")
                .expect("missing EasingDirection item"),
            repeat_count: 0.0,
            reverses: false,
            delay_time: 0.0,
        }
    }

    #[test]
    fn fields_roundtrip() {
        let t = default_tween_info();
        assert_eq!(t.time, 1.0);
        assert_eq!(t.easing_style.name, "Quad");
        assert_eq!(t.easing_direction.name, "Out");
        assert_eq!(t.repeat_count, 0.0);
        assert!(!t.reverses);
        assert_eq!(t.delay_time, 0.0);
    }

    #[test]
    fn equality_is_by_value() {
        assert_eq!(default_tween_info(), default_tween_info());
        let mut other = default_tween_info();
        other.reverses = true;
        assert_ne!(default_tween_info(), other);
    }

    #[test]
    fn display_matches_engine_default_notation() {
        // The engine's own default value notation for TweenInfo.new().
        assert_eq!(
            default_tween_info().to_string(),
            "TweenInfo(Time:1 DelayTime:0 RepeatCount:0 Reverses:False EasingDirection:Out EasingStyle:Quad)"
        );
    }
}
