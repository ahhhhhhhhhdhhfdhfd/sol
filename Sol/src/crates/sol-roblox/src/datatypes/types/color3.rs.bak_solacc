#![allow(clippy::many_single_char_names)]

use core::fmt;
use std::ops;

use glam::Vec3;
use mlua::{Variadic, prelude::*};
use rbx_dom_weak::types::{Color3 as DomColor3, Color3uint8 as DomColor3uint8};

use sol_utils::TableBuilder;

use crate::{datatypes::util::format_f32_luau, exports::LuaExportsTable};

use super::super::*;

/**
    An implementation of the [Color3](https://create.roblox.com/docs/reference/engine/datatypes/Color3) Roblox datatype.

    This implements all documented properties, methods & constructors of the Color3 class as of November 2026.

    It also implements math operations for addition, subtraction, multiplication, and division,
    all of which are suspiciously missing from the Roblox implementation of the Color3 datatype.
*/
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color3 {
    pub(crate) r: f32,
    pub(crate) g: f32,
    pub(crate) b: f32,
}

impl LuaExportsTable for Color3 {
    const EXPORT_NAME: &'static str = "Color3";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let color3_from_rgb = |_: &Lua, (r, g, b): (f32, f32, f32)| {
            // All three channels are required: the engine binding reads them
            // with luaL_checknumber, so fromRGB() errors on a real Roblox.
            Ok(Color3 {
                r: r / 255f32,
                g: g / 255f32,
                b: b / 255f32,
            })
        };

        let color3_from_hsv = |_: &Lua, (h, s, v): (f32, f32, f32)| {
            // https://axonflux.com/handy-rgb-to-hsl-and-rgb-to-hsv-color-model-c
            let i = (h * 6.0).floor();
            let f = h * 6.0 - i;
            let p = v * (1.0 - s);
            let q = v * (1.0 - f * s);
            let t = v * (1.0 - (1.0 - f) * s);

            // Wrap the sector into 0..=5 the way Roblox does: hues outside
            // [0, 1) (including negatives) wrap around instead of failing.
            let sector = if i.is_nan() {
                0
            } else {
                i.rem_euclid(6.0) as u8
            };
            let (r, g, b) = match sector {
                0 => (v, t, p),
                1 => (q, v, p),
                2 => (p, v, t),
                3 => (p, q, v),
                4 => (t, p, v),
                _ => (v, p, q),
            };

            Ok(Color3 { r, g, b })
        };

        let color3_from_hex = |_: &Lua, hex: String| {
            let trimmed = hex
                .strip_prefix('#')
                .unwrap_or(hex.as_str())
                .to_ascii_uppercase();
            let chars = if trimmed.len() == 3 {
                (
                    u8::from_str_radix(&trimmed[..1].repeat(2), 16),
                    u8::from_str_radix(&trimmed[1..2].repeat(2), 16),
                    u8::from_str_radix(&trimmed[2..3].repeat(2), 16),
                )
            } else if trimmed.len() == 6 {
                (
                    u8::from_str_radix(&trimmed[..2], 16),
                    u8::from_str_radix(&trimmed[2..4], 16),
                    u8::from_str_radix(&trimmed[4..6], 16),
                )
            } else {
                return Err(LuaError::RuntimeError(format!(
                    "Hex color string must be 3 or 6 characters long, got {} character{}",
                    trimmed.len(),
                    if trimmed.len() == 1 { "" } else { "s" }
                )));
            };
            match chars {
                (Ok(r), Ok(g), Ok(b)) => Ok(Color3 {
                    r: (r as f32) / 255f32,
                    g: (g as f32) / 255f32,
                    b: (b as f32) / 255f32,
                }),
                _ => Err(LuaError::RuntimeError(format!(
                    "Unable to convert characters to hex value: '{trimmed}'",
                ))),
            }
        };

        let color3_new = |_: &Lua, (r, g, b): (Option<f32>, Option<f32>, Option<f32>)| {
            Ok(Color3 {
                r: r.unwrap_or_default(),
                g: g.unwrap_or_default(),
                b: b.unwrap_or_default(),
            })
        };

        TableBuilder::new(lua)?
            .with_function("fromRGB", color3_from_rgb)?
            .with_function("fromHSV", color3_from_hsv)?
            .with_function("fromHex", color3_from_hex)?
            .with_function("new", color3_new)?
            .build_readonly()
    }
}

impl FromLua for Color3 {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        if let LuaValue::UserData(ud) = value {
            Ok(*ud.borrow::<Color3>()?)
        } else {
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "Color3".to_string(),
                message: None,
            })
        }
    }
}

impl LuaUserData for Color3 {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("R", |_, this| Ok(this.r));
        fields.add_field_method_get("G", |_, this| Ok(this.g));
        fields.add_field_method_get("B", |_, this| Ok(this.b));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Methods
        methods.add_method(
            "Lerp",
            |_, this, (rhs, alpha): (LuaUserDataRef<Color3>, f32)| {
                let v3_this = Vec3::new(this.r, this.g, this.b);
                let v3_rhs = Vec3::new(rhs.r, rhs.g, rhs.b);
                let v3 = v3_this.lerp(v3_rhs, alpha);
                Ok(Color3 {
                    r: v3.x,
                    g: v3.y,
                    b: v3.z,
                })
            },
        );
        methods.add_method("ToHSV", |_, this, ()| {
            // https://axonflux.com/handy-rgb-to-hsl-and-rgb-to-hsv-color-model-c
            let (r, g, b) = (this.r, this.g, this.b);
            // A NaN component poisons every output in Roblox's formula.
            if r.is_nan() || g.is_nan() || b.is_nan() {
                return Ok((f32::NAN, f32::NAN, f32::NAN));
            }
            let min = r.min(g).min(b);
            let max = r.max(g).max(b);
            let diff = max - min;

            #[allow(clippy::float_cmp)]
            let hue = (match max {
                max if max == min => 0.0,
                max if max == r => (g - b) / diff + (if g < b { 6.0 } else { 0.0 }),
                max if max == g => (b - r) / diff + 2.0,
                max if max == b => (r - g) / diff + 4.0,
                _ => unreachable!(),
            }) / 6.0;

            let sat = if max == 0.0 {
                0.0
            } else {
                (diff / max).clamp(0.0, 1.0)
            };

            Ok((hue, sat, max))
        });
        methods.add_method("ToHex", |_, this, ()| {
            Ok(format!(
                "{:02x}{:02x}{:02x}",
                (this.r * 255.0)
                    .clamp(u8::MIN as f32, u8::MAX as f32)
                    .round() as u8,
                (this.g * 255.0)
                    .clamp(u8::MIN as f32, u8::MAX as f32)
                    .round() as u8,
                (this.b * 255.0)
                    .clamp(u8::MIN as f32, u8::MAX as f32)
                    .round() as u8,
            ))
        });
        methods.add_method("GetLuminance", |_, this, ()| Ok(this.luminance()));
        methods.add_method(
            "GetContrastRatio",
            |_, this, other: LuaUserDataRef<Color3>| Ok(this.contrast_ratio(*other)),
        );
        methods.add_method(
            "GetContrastingColor",
            |_, this, candidates: Variadic<LuaUserDataRef<Color3>>| {
                let candidates = if candidates.is_empty() {
                    let black = Color3::default();
                    let white = Color3 {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                    };
                    vec![black, white]
                } else {
                    candidates.iter().map(|c| **c).collect()
                };
                // NOTE: Ties must go to the earliest candidate, so this can not use max_by,
                // which returns the last of multiple equal elements instead of the first
                Ok(candidates.into_iter().reduce(|best, candidate| {
                    if this.contrast_ratio(candidate) > this.contrast_ratio(best) {
                        candidate
                    } else {
                        best
                    }
                }))
            },
        );
        // Metamethods
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
        methods.add_meta_method(LuaMetaMethod::Unm, userdata_impl_unm);
        methods.add_meta_method(LuaMetaMethod::Add, userdata_impl_add);
        methods.add_meta_method(LuaMetaMethod::Sub, userdata_impl_sub);
        methods.add_meta_function(LuaMetaMethod::Mul, userdata_impl_mul_f32::<Self>);
        methods.add_meta_method(LuaMetaMethod::Div, userdata_impl_div_f32);
    }
}

impl Color3 {
    /**
        Gets the relative luminance of the color, as defined by WCAG 2.1.

        Components are clamped to the 0 - 1 range first, the same as in
        Roblox, so out-of-range colors act like their clamped equivalents.

        See <https://www.w3.org/TR/WCAG21/#dfn-relative-luminance>
    */
    #[must_use]
    pub fn luminance(self) -> f32 {
        let linear = |c: f32| {
            let c = c.clamp(0.0, 1.0);
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /**
        Gets the contrast ratio between this color and another, as defined by WCAG 2.1.

        See <https://www.w3.org/TR/WCAG21/#dfn-contrast-ratio>
    */
    #[must_use]
    pub fn contrast_ratio(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

impl Default for Color3 {
    fn default() -> Self {
        Self {
            r: 0f32,
            g: 0f32,
            b: 0f32,
        }
    }
}

impl fmt::Display for Color3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}, {}, {}",
            format_f32_luau(self.r),
            format_f32_luau(self.g),
            format_f32_luau(self.b)
        )
    }
}

impl ops::Neg for Color3 {
    type Output = Self;
    fn neg(self) -> Self::Output {
        Color3 {
            r: -self.r,
            g: -self.g,
            b: -self.b,
        }
    }
}

impl ops::Add for Color3 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self::Output {
        Color3 {
            r: self.r + rhs.r,
            g: self.g + rhs.g,
            b: self.b + rhs.b,
        }
    }
}

impl ops::Sub for Color3 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self::Output {
        Color3 {
            r: self.r - rhs.r,
            g: self.g - rhs.g,
            b: self.b - rhs.b,
        }
    }
}

impl ops::Mul for Color3 {
    type Output = Color3;
    fn mul(self, rhs: Self) -> Self::Output {
        Color3 {
            r: self.r * rhs.r,
            g: self.g * rhs.g,
            b: self.b * rhs.b,
        }
    }
}

impl ops::Mul<f32> for Color3 {
    type Output = Color3;
    fn mul(self, rhs: f32) -> Self::Output {
        Color3 {
            r: self.r * rhs,
            g: self.g * rhs,
            b: self.b * rhs,
        }
    }
}

impl ops::Div for Color3 {
    type Output = Color3;
    fn div(self, rhs: Self) -> Self::Output {
        Color3 {
            r: self.r / rhs.r,
            g: self.g / rhs.g,
            b: self.b / rhs.b,
        }
    }
}

impl ops::Div<f32> for Color3 {
    type Output = Color3;
    fn div(self, rhs: f32) -> Self::Output {
        Color3 {
            r: self.r / rhs,
            g: self.g / rhs,
            b: self.b / rhs,
        }
    }
}

impl From<DomColor3> for Color3 {
    fn from(v: DomColor3) -> Self {
        Self {
            r: v.r,
            g: v.g,
            b: v.b,
        }
    }
}

impl From<Color3> for DomColor3 {
    fn from(v: Color3) -> Self {
        Self {
            r: v.r,
            g: v.g,
            b: v.b,
        }
    }
}

impl From<DomColor3uint8> for Color3 {
    fn from(v: DomColor3uint8) -> Self {
        Color3::from(DomColor3::from(v))
    }
}

impl From<Color3> for DomColor3uint8 {
    fn from(v: Color3) -> Self {
        DomColor3uint8::from(DomColor3::from(v))
    }
}
