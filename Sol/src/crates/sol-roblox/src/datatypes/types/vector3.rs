use core::fmt;
use std::ops;

use glam::Vec3;
use mlua::{Variadic, prelude::*};
use rbx_dom_weak::types::Vector3 as DomVector3;

use sol_utils::{TableBuilder, fmt::write_number};

use crate::{
    datatypes::util::{flush_subnormal_f32, format_f32_9g, round_float_decimal, unit_vec3_safe},
    exports::LuaExportsTable,
};

use super::{super::*, EnumItem};

/**
    An implementation of the [Vector3](https://create.roblox.com/docs/reference/engine/datatypes/Vector3)
    Roblox datatype, backed by [`glam::Vec3`].

    This implements all documented properties, methods &
    constructors of the Vector3 class as of November 2026.

    Note that this does not use native Luau vectors to simplify implementation
    and instead allow us to implement all abovementioned APIs accurately.
*/
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vector3(pub Vec3);

// Roblox runs with denormals-are-zero, so subnormal components behave as zero
// when consumed by `Dot`/`Cross`/`Angle` even though they are stored verbatim.
fn flushed(v: Vec3) -> Vec3 {
    Vec3::new(
        flush_subnormal_f32(v.x),
        flush_subnormal_f32(v.y),
        flush_subnormal_f32(v.z),
    )
}

fn angle_vector(value: &LuaValue, index: usize) -> LuaResult<Vec3> {
    let kind = match value {
        LuaValue::Vector(v) => return Ok(flushed(Vec3::new(v.x(), v.y(), v.z()))),
        LuaValue::UserData(ud) => {
            if let Ok(v) = ud.borrow::<Vector3>() {
                return Ok(flushed(v.0));
            }
            ud.type_name()?.to_string_lossy()
        }
        LuaValue::Integer(_) => "number".to_owned(),
        other => other.type_name().to_owned(),
    };
    Err(LuaError::runtime(format!(
        "invalid argument #{index} (Vector3 expected, got {kind})"
    )))
}

fn angle_dot(a: Vec3, b: Vec3) -> f32 {
    let products = flushed(a * b);
    flush_subnormal_f32(flush_subnormal_f32(products.x + products.y) + products.z)
}

impl LuaExportsTable for Vector3 {
    const EXPORT_NAME: &'static str = "Vector3";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let vector3_from_axis = |_: &Lua, normal_id: LuaUserDataRef<EnumItem>| {
            if normal_id.parent.desc.name == "Axis" {
                Ok(match normal_id.name.as_str() {
                    "X" => Vector3(Vec3::X),
                    "Y" => Vector3(Vec3::Y),
                    "Z" => Vector3(Vec3::Z),
                    name => {
                        return Err(LuaError::RuntimeError(format!(
                            "Axis '{name}' is not known",
                        )));
                    }
                })
            } else {
                Err(LuaError::RuntimeError(format!(
                    "EnumItem must be a Axis, got {}",
                    normal_id.parent.desc.name
                )))
            }
        };

        let vector3_from_normal_id = |_: &Lua, normal_id: LuaUserDataRef<EnumItem>| {
            if normal_id.parent.desc.name == "NormalId" {
                Ok(match normal_id.name.as_str() {
                    "Left" => Vector3(-Vec3::X),
                    "Top" => Vector3(Vec3::Y),
                    "Front" => Vector3(-Vec3::Z),
                    "Right" => Vector3(Vec3::X),
                    "Bottom" => Vector3(-Vec3::Y),
                    "Back" => Vector3(Vec3::Z),
                    name => {
                        return Err(LuaError::RuntimeError(format!(
                            "NormalId '{name}' is not known",
                        )));
                    }
                })
            } else {
                Err(LuaError::RuntimeError(format!(
                    "EnumItem must be a NormalId, got {}",
                    normal_id.parent.desc.name
                )))
            }
        };

        let vector3_new = |_: &Lua, (x, y, z): (Option<f32>, Option<f32>, Option<f32>)| {
            Ok(Vector3(Vec3 {
                x: x.unwrap_or_default(),
                y: y.unwrap_or_default(),
                z: z.unwrap_or_default(),
            }))
        };

        TableBuilder::new(lua)?
            .with_value("xAxis", Vector3(Vec3::X))?
            .with_value("yAxis", Vector3(Vec3::Y))?
            .with_value("zAxis", Vector3(Vec3::Z))?
            .with_value("zero", Vector3(Vec3::ZERO))?
            .with_value("one", Vector3(Vec3::ONE))?
            .with_function("fromAxis", vector3_from_axis)?
            .with_function("fromNormalId", vector3_from_normal_id)?
            .with_function("new", vector3_new)?
            .build_readonly()
    }
}

impl LuaUserData for Vector3 {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Magnitude", |_, this| Ok(this.0.length()));
        fields.add_field_method_get("Unit", |_, this| Ok(Vector3(unit_vec3_safe(this.0))));
        fields.add_field_method_get("X", |_, this| Ok(this.0.x));
        fields.add_field_method_get("Y", |_, this| Ok(this.0.y));
        fields.add_field_method_get("Z", |_, this| Ok(this.0.z));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Methods
        methods.add_method("Angle", |_, this, args: LuaMultiValue| {
            let Some(rhs) = args.front() else {
                return Err(LuaError::runtime(
                    "Invalid number of arguments: 1, Vector3.Angle expect 2 or 3",
                ));
            };
            let a = flushed(this.0);
            let b = angle_vector(rhs, 2)?;
            let cross = flushed(a.cross(b));
            // atan2 retains small rotations even when the normalized dot rounds to one.
            let magnitude = angle_dot(cross, cross).sqrt();
            let angle =
                f64::from(magnitude.atan2(angle_dot(a, b))).clamp(0.0, std::f64::consts::PI);
            if let Some(axis) = args.get(1)
                && angle_dot(cross, angle_vector(axis, 3)?) < 0.0
            {
                return Ok(-angle);
            }
            Ok(angle)
        });
        methods.add_method("Cross", |_, this, rhs: LuaUserDataRef<Vector3>| {
            Ok(Vector3(flushed(this.0).cross(flushed(rhs.0))))
        });
        methods.add_method("Dot", |_, this, rhs: LuaUserDataRef<Vector3>| {
            Ok(flushed(this.0).dot(flushed(rhs.0)))
        });
        methods.add_method(
            "FuzzyEq",
            |_, this, (rhs, epsilon): (LuaUserDataRef<Vector3>, Option<f32>)| {
                // Math::fuzzyEq (App/include/util/Math.h:99) is
                // `a == b || |a - b| <= (|a| + 1) * epsilon`, per component,
                // and the Luau binding fabs's the epsilon argument and has no
                // upper bound on it.
                let epsilon = epsilon.unwrap_or(1e-5).abs();
                let fuzzy = |a: f32, b: f32| a == b || (a - b).abs() <= (a.abs() + 1.0) * epsilon;
                Ok(
                    fuzzy(this.0.x, rhs.0.x)
                        && fuzzy(this.0.y, rhs.0.y)
                        && fuzzy(this.0.z, rhs.0.z),
                )
            },
        );
        methods.add_method(
            "Lerp",
            |_, this, (rhs, alpha): (LuaUserDataRef<Vector3>, f32)| {
                Ok(Vector3(this.0.lerp(rhs.0, alpha)))
            },
        );
        methods.add_method("Max", |_, this, rhs: Variadic<LuaUserDataRef<Vector3>>| {
            // Componentwise `maxps` semantics: a NaN *operand* propagates from
            // the right-hand side instead of being dropped like `f32::max` does.
            let mut result = this.0;
            for vec in rhs {
                result = Vec3::new(
                    if result.x >= vec.0.x { result.x } else { vec.0.x },
                    if result.y >= vec.0.y { result.y } else { vec.0.y },
                    if result.z >= vec.0.z { result.z } else { vec.0.z },
                );
            }
            Ok(Vector3(result))
        });
        methods.add_method("Min", |_, this, rhs: Variadic<LuaUserDataRef<Vector3>>| {
            let mut result = this.0;
            for vec in rhs {
                result = Vec3::new(
                    if result.x <= vec.0.x { result.x } else { vec.0.x },
                    if result.y <= vec.0.y { result.y } else { vec.0.y },
                    if result.z <= vec.0.z { result.z } else { vec.0.z },
                );
            }
            Ok(Vector3(result))
        });
        methods.add_method("Abs", |_, this, ()| Ok(Vector3(this.0.abs())));
        methods.add_method("Ceil", |_, this, ()| Ok(Vector3(this.0.ceil())));
        methods.add_method("Floor", |_, this, ()| Ok(Vector3(this.0.floor())));
        methods.add_method("Sign", |_, this, ()| {
            // Sign is (-1, 0, 1) per component - zero components give zero,
            // unlike Rust's `f32::signum` which gives +-1 for +-0.
            let sign = |v: f32| {
                if v > 0.0 {
                    1.0
                } else if v < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            };
            Ok(Vector3(Vec3::new(
                sign(this.0.x),
                sign(this.0.y),
                sign(this.0.z),
            )))
        });
        // Metamethods
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        // Direct vectors use Luau numbers. Ray and Region3 use the nine-digit Display below.
        methods.add_meta_method(LuaMetaMethod::ToString, |lua, this, ()| {
            let v = flushed(this.0);
            let mut text = String::with_capacity(64);
            for component in [v.x, v.y, v.z] {
                if !text.is_empty() {
                    text.push_str(", ");
                }
                let n = f64::from(component);
                if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                    write_number(&mut text, n).expect("writing to a String");
                } else {
                    // Luau rounds halfway decimal digits to even; Rust's shortest format does not.
                    let number = LuaString::from_lua(LuaValue::Number(n), lua)?;
                    text.push_str(&number.to_str()?);
                }
            }
            Ok(text)
        });
        methods.add_meta_method(LuaMetaMethod::Unm, userdata_impl_unm);
        methods.add_meta_method(LuaMetaMethod::Add, userdata_impl_add);
        methods.add_meta_method(LuaMetaMethod::Sub, userdata_impl_sub);
        methods.add_meta_function(LuaMetaMethod::Mul, userdata_impl_mul_f32::<Self>);
        methods.add_meta_method(LuaMetaMethod::Div, userdata_impl_div_f32);
        methods.add_meta_method(LuaMetaMethod::IDiv, userdata_impl_idiv_f32);
    }
}

impl fmt::Display for Vector3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}, {}, {}",
            format_f32_9g(self.0.x),
            format_f32_9g(self.0.y),
            format_f32_9g(self.0.z)
        )
    }
}

impl ops::Neg for Vector3 {
    type Output = Self;
    fn neg(self) -> Self::Output {
        Vector3(-self.0)
    }
}

impl ops::Add for Vector3 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self::Output {
        Vector3(self.0 + rhs.0)
    }
}

impl ops::Sub for Vector3 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self::Output {
        Vector3(self.0 - rhs.0)
    }
}

impl ops::Mul for Vector3 {
    type Output = Vector3;
    fn mul(self, rhs: Self) -> Self::Output {
        Self(self.0 * rhs.0)
    }
}

impl ops::Mul<f32> for Vector3 {
    type Output = Vector3;
    fn mul(self, rhs: f32) -> Self::Output {
        Self(self.0 * rhs)
    }
}

impl ops::Div for Vector3 {
    type Output = Vector3;
    fn div(self, rhs: Self) -> Self::Output {
        Self(self.0 / rhs.0)
    }
}

impl ops::Div<f32> for Vector3 {
    type Output = Vector3;
    fn div(self, rhs: f32) -> Self::Output {
        Self(self.0 / rhs)
    }
}

impl IDiv for Vector3 {
    type Output = Vector3;
    fn idiv(self, rhs: Self) -> Self::Output {
        Self((self.0 / rhs.0).floor())
    }
}

impl IDiv<f32> for Vector3 {
    type Output = Vector3;
    fn idiv(self, rhs: f32) -> Self::Output {
        Self((self.0 / rhs).floor())
    }
}

impl From<DomVector3> for Vector3 {
    fn from(v: DomVector3) -> Self {
        Vector3(Vec3 {
            x: v.x,
            y: v.y,
            z: v.z,
        })
    }
}

impl From<Vector3> for DomVector3 {
    fn from(v: Vector3) -> Self {
        DomVector3 {
            x: round_float_decimal(v.0.x),
            y: round_float_decimal(v.0.y),
            z: round_float_decimal(v.0.z),
        }
    }
}
