use core::fmt;

use mlua::prelude::*;
use rbx_dom_weak::types::{
    ColorSequence as DomColorSequence, ColorSequenceKeypoint as DomColorSequenceKeypoint,
};

use sol_utils::TableBuilder;

use crate::datatypes::util::validate_sequence_times;
use crate::exports::LuaExportsTable;

use super::{super::*, Color3, ColorSequenceKeypoint};

/**
    An implementation of the [ColorSequence](https://create.roblox.com/docs/reference/engine/datatypes/ColorSequence) Roblox datatype.

    This implements all documented properties, methods & constructors of the `ColorSequence` class as of November 2026.
*/
#[derive(Debug, Clone, PartialEq)]
pub struct ColorSequence {
    pub(crate) keypoints: Vec<ColorSequenceKeypoint>,
}

impl LuaExportsTable for ColorSequence {
    const EXPORT_NAME: &'static str = "ColorSequence";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        type ArgsColor = LuaUserDataRef<Color3>;
        type ArgsColors = (LuaUserDataRef<Color3>, LuaUserDataRef<Color3>);
        type ArgsKeypoints = Vec<LuaUserDataRef<ColorSequenceKeypoint>>;

        let color_sequence_new = |lua: &Lua, args: LuaMultiValue| {
            // Two or more arguments is always the (start, end) pair: a bad
            // second argument must error, never be dropped by the single-color
            // conversion (from_lua_multi ignores extra arguments).
            if args.len() >= 2 {
                return match ArgsColors::from_lua_multi(args, lua) {
                    Ok((c0, c1)) => Ok(ColorSequence {
                        keypoints: vec![
                            ColorSequenceKeypoint {
                                time: 0.0,
                                color: *c0,
                            },
                            ColorSequenceKeypoint {
                                time: 1.0,
                                color: *c1,
                            },
                        ],
                    }),
                    Err(_) => Err(LuaError::RuntimeError(
                        "Invalid arguments to constructor".to_string(),
                    )),
                };
            }
            if let Ok(color) = ArgsColor::from_lua_multi(args.clone(), lua) {
                // Single-arg: ColorSequence.new(color) — uniform color
                Ok(ColorSequence {
                    keypoints: vec![
                        ColorSequenceKeypoint {
                            time: 0.0,
                            color: *color,
                        },
                        ColorSequenceKeypoint {
                            time: 1.0,
                            color: *color,
                        },
                    ],
                })
            } else if let Ok(keypoints) = ArgsKeypoints::from_lua_multi(args, lua) {
                let times = keypoints.iter().map(|k| k.time).collect::<Vec<_>>();
                validate_sequence_times("ColorSequence", &times)?;
                Ok(ColorSequence {
                    keypoints: keypoints.iter().map(|k| **k).collect(),
                })
            } else {
                // FUTURE: Better error message here using given arg types
                Err(LuaError::RuntimeError(
                    "Invalid arguments to constructor".to_string(),
                ))
            }
        };

        TableBuilder::new(lua)?
            .with_function("new", color_sequence_new)?
            .build_readonly()
    }
}

impl LuaUserData for ColorSequence {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Keypoints", |_, this| Ok(this.keypoints.clone()));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Evaluate", |_, this, alpha: f32| {
            Ok(this.evaluate(alpha))
        });
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl ColorSequence {
    fn evaluate(&self, alpha: f32) -> Color3 {
        let keypoints = &self.keypoints;
        if keypoints.is_empty() {
            return Color3::default();
        }
        // Outside the keypoint span the engine returns the end colors - it
        // does not clamp alpha to [0, 1] and re-interpolate.
        if alpha <= keypoints[0].time {
            return keypoints[0].color;
        }
        // The first segment whose end time is at or past alpha contains it.
        for pair in keypoints.windows(2) {
            let start = pair[0];
            let end = pair[1];
            if alpha <= end.time {
                // A zero-length segment evaluates to its end keypoint.
                let span = end.time - start.time;
                let t = if span <= 0.0 {
                    1.0
                } else {
                    (alpha - start.time) / span
                };
                let (a, b) = (start.color, end.color);
                return Color3 {
                    r: a.r + (b.r - a.r) * t,
                    g: a.g + (b.g - a.g) * t,
                    b: a.b + (b.b - a.b) * t,
                };
            }
        }
        keypoints[keypoints.len() - 1].color
    }
}

impl fmt::Display for ColorSequence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Each keypoint already ends with a space; Roblox concatenates them.
        for keypoint in &self.keypoints {
            write!(f, "{keypoint}")?;
        }
        Ok(())
    }
}

impl From<DomColorSequence> for ColorSequence {
    fn from(v: DomColorSequence) -> Self {
        Self {
            keypoints: v
                .keypoints
                .iter()
                .copied()
                .map(ColorSequenceKeypoint::from)
                .collect(),
        }
    }
}

impl From<ColorSequence> for DomColorSequence {
    fn from(v: ColorSequence) -> Self {
        Self {
            keypoints: v
                .keypoints
                .iter()
                .copied()
                .map(DomColorSequenceKeypoint::from)
                .collect(),
        }
    }
}
