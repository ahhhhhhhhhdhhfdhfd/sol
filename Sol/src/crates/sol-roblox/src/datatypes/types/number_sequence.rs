use core::fmt;

use mlua::prelude::*;
use rbx_dom_weak::types::{
    NumberSequence as DomNumberSequence, NumberSequenceKeypoint as DomNumberSequenceKeypoint,
};

use sol_utils::TableBuilder;

use crate::datatypes::util::validate_sequence_times;
use crate::exports::LuaExportsTable;

use super::{super::*, NumberSequenceKeypoint};

/**
    An implementation of the [NumberSequence](https://create.roblox.com/docs/reference/engine/datatypes/NumberSequence) Roblox datatype.

    This implements all documented properties, methods & constructors of the `NumberSequence` class as of November 2026.
*/
#[derive(Debug, Clone, PartialEq)]
pub struct NumberSequence {
    pub(crate) keypoints: Vec<NumberSequenceKeypoint>,
}

impl LuaExportsTable for NumberSequence {
    const EXPORT_NAME: &'static str = "NumberSequence";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        type ArgsValue = f32;
        type ArgsValues = (f32, f32);
        type ArgsKeypoints = Vec<LuaUserDataRef<NumberSequenceKeypoint>>;

        let number_sequence_new = |lua: &Lua, args: LuaMultiValue| {
            // Two or more arguments is always the (start, end) ramp: a bad
            // second argument must error, never be dropped by the single-value
            // conversion (from_lua_multi ignores extra arguments).
            if args.len() >= 2 {
                return match ArgsValues::from_lua_multi(args, lua) {
                    Ok((v0, v1)) => Ok(NumberSequence {
                        keypoints: vec![
                            NumberSequenceKeypoint {
                                time: 0.0,
                                value: v0,
                                envelope: 0.0,
                            },
                            NumberSequenceKeypoint {
                                time: 1.0,
                                value: v1,
                                envelope: 0.0,
                            },
                        ],
                    }),
                    Err(_) => Err(LuaError::RuntimeError(
                        "Invalid arguments to constructor".to_string(),
                    )),
                };
            }
            if let Ok(value) = ArgsValue::from_lua_multi(args.clone(), lua) {
                // Single-arg: NumberSequence.new(value) — uniform value
                Ok(NumberSequence {
                    keypoints: vec![
                        NumberSequenceKeypoint {
                            time: 0.0,
                            value,
                            envelope: 0.0,
                        },
                        NumberSequenceKeypoint {
                            time: 1.0,
                            value,
                            envelope: 0.0,
                        },
                    ],
                })
            } else if let Ok(keypoints) = ArgsKeypoints::from_lua_multi(args, lua) {
                let times = keypoints.iter().map(|k| k.time).collect::<Vec<_>>();
                validate_sequence_times("NumberSequence", &times)?;
                Ok(NumberSequence {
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
            .with_function("new", number_sequence_new)?
            .build_readonly()
    }
}

impl LuaUserData for NumberSequence {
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

impl NumberSequence {
    fn evaluate(&self, alpha: f32) -> f32 {
        let keypoints = &self.keypoints;
        if keypoints.is_empty() {
            return 0.0;
        }
        // Outside the keypoint span the engine returns the end values - it
        // does not clamp alpha to [0, 1] and re-interpolate, which extrapolates
        // whenever a keypoint sits off 0 or 1.
        if alpha <= keypoints[0].time {
            return keypoints[0].value;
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
                let value = start.value + (end.value - start.value) * t;
                let envelope = start.envelope + (end.envelope - start.envelope) * t;
                // The envelope adds a sinusoidal bump that peaks mid-segment.
                return value + envelope * (core::f32::consts::PI * t).sin();
            }
        }
        keypoints[keypoints.len() - 1].value
    }
}

impl fmt::Display for NumberSequence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Each keypoint already ends with a space; Roblox concatenates them.
        for keypoint in &self.keypoints {
            write!(f, "{keypoint}")?;
        }
        Ok(())
    }
}

impl From<DomNumberSequence> for NumberSequence {
    fn from(v: DomNumberSequence) -> Self {
        Self {
            keypoints: v
                .keypoints
                .iter()
                .copied()
                .map(NumberSequenceKeypoint::from)
                .collect(),
        }
    }
}

impl From<NumberSequence> for DomNumberSequence {
    fn from(v: NumberSequence) -> Self {
        Self {
            keypoints: v
                .keypoints
                .iter()
                .copied()
                .map(DomNumberSequenceKeypoint::from)
                .collect(),
        }
    }
}

/**
    Formats an f32 the way C's `printf("%.*g", precision, value)` does, which is
    how the engine's datatype `toString` paths print floats: six significant
    digits for most types, nine for the ones that round-trip a float32 exactly.
    NaN keeps the MSVC spelling (`-nan(ind)` / `nan(ind)`), infinities `inf`.
*/
pub(crate) fn format_f32_g(value: f32, precision: usize) -> String {
    if value.is_nan() {
        return if value.is_sign_negative() {
            "-nan(ind)".to_string()
        } else {
            "nan(ind)".to_string()
        };
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    let value = f64::from(value);
    let precision = precision.max(1);
    // %g converts with %e first, then picks the shorter style from the
    // exponent the rounded conversion produced.
    let scientific = format!("{:.*e}", precision - 1, value);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("Rust always prints an exponent here");
    let exponent: i32 = exponent.parse().expect("Rust prints a plain integer");
    if exponent < -4 || exponent >= precision as i32 {
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
    } else {
        let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
        let fixed = format!("{:.*}", decimals, value);
        if fixed.contains('.') {
            fixed
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        } else {
            fixed
        }
    }
}
