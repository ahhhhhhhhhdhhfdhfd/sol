use core::fmt;
use std::ops;

use glam::IVec3;
use mlua::prelude::*;
use rbx_dom_weak::types::Vector3int16 as DomVector3int16;

use sol_utils::TableBuilder;

use crate::datatypes::util::{int16_from, wrap_i16};
use crate::exports::LuaExportsTable;

use super::super::*;

/**
    An implementation of the [Vector3int16](https://create.roblox.com/docs/reference/engine/datatypes/Vector3int16)
    Roblox datatype, backed by [`glam::IVec3`].

    This implements all documented properties, methods &
    constructors of the Vector3int16 class as of November 2026.
*/
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vector3int16(pub IVec3);

impl LuaExportsTable for Vector3int16 {
    const EXPORT_NAME: &'static str = "Vector3int16";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let vector3int16_new = |_: &Lua, (x, y, z): (Option<f64>, Option<f64>, Option<f64>)| {
            Ok(Vector3int16(IVec3 {
                x: int16_from(x)?,
                y: int16_from(y)?,
                z: int16_from(z)?,
            }))
        };

        TableBuilder::new(lua)?
            .with_function("new", vector3int16_new)?
            .build_readonly()
    }
}

impl LuaUserData for Vector3int16 {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("X", |_, this| Ok(this.0.x));
        fields.add_field_method_get("Y", |_, this| Ok(this.0.y));
        fields.add_field_method_get("Z", |_, this| Ok(this.0.z));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
        methods.add_meta_method(LuaMetaMethod::Unm, userdata_impl_unm);
        methods.add_meta_method(LuaMetaMethod::Add, userdata_impl_add);
        methods.add_meta_method(LuaMetaMethod::Sub, userdata_impl_sub);
        methods.add_meta_function(LuaMetaMethod::Mul, userdata_impl_mul_i32::<Self>);
        methods.add_meta_method(LuaMetaMethod::Div, userdata_impl_div_i32);
    }
}

impl fmt::Display for Vector3int16 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}, {}, {}", self.0.x, self.0.y, self.0.z)
    }
}

impl Vector3int16 {
    fn wrapped(v: IVec3) -> Self {
        Self(IVec3 {
            x: wrap_i16(i64::from(v.x)),
            y: wrap_i16(i64::from(v.y)),
            z: wrap_i16(i64::from(v.z)),
        })
    }
}

impl ops::Neg for Vector3int16 {
    type Output = Self;
    fn neg(self) -> Self::Output {
        Self::wrapped(-self.0)
    }
}

impl ops::Add for Vector3int16 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self::Output {
        Self::wrapped(self.0 + rhs.0)
    }
}

impl ops::Sub for Vector3int16 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self::Output {
        Self::wrapped(self.0 - rhs.0)
    }
}

impl ops::Mul for Vector3int16 {
    type Output = Vector3int16;
    fn mul(self, rhs: Self) -> Self::Output {
        Self::wrapped(self.0 * rhs.0)
    }
}

impl ops::Mul<i32> for Vector3int16 {
    type Output = Vector3int16;
    fn mul(self, rhs: i32) -> Self::Output {
        // The engine multiplies at full integer width and wraps the result to
        // int16; the i64 product cannot overflow.
        Self(IVec3 {
            x: wrap_i16(i64::from(self.0.x) * i64::from(rhs)),
            y: wrap_i16(i64::from(self.0.y) * i64::from(rhs)),
            z: wrap_i16(i64::from(self.0.z) * i64::from(rhs)),
        })
    }
}

impl ops::Div for Vector3int16 {
    type Output = Vector3int16;
    fn div(self, rhs: Self) -> Self::Output {
        Self::wrapped(self.0 / rhs.0)
    }
}

impl ops::Div<i32> for Vector3int16 {
    type Output = Vector3int16;
    fn div(self, rhs: i32) -> Self::Output {
        Self::wrapped(self.0 / rhs)
    }
}



impl From<DomVector3int16> for Vector3int16 {
    fn from(v: DomVector3int16) -> Self {
        Vector3int16(IVec3 {
            x: i32::from(v.x),
            y: i32::from(v.y),
            z: i32::from(v.z),
        })
    }
}

impl From<Vector3int16> for DomVector3int16 {
    fn from(v: Vector3int16) -> Self {
        // Components stay in the int16 range, so this is the engine's
        // two's complement wrap, never a clamp.
        DomVector3int16 {
            x: v.0.x as i16,
            y: v.0.y as i16,
            z: v.0.z as i16,
        }
    }
}

impl CheckedDiv for Vector3int16 {
    type Output = Vector3int16;
    fn checked_div(self, rhs: Self) -> Option<Self::Output> {
        // Integer division by zero errors on real Roblox (userdata.rs
        // reports "Divide by zero exception" when this yields None).
        if rhs.0.x == 0 || rhs.0.y == 0 || rhs.0.z == 0 {
            return None;
        }
        Some(self / rhs)
    }
}

impl CheckedDiv<i32> for Vector3int16 {
    type Output = Vector3int16;
    fn checked_div(self, rhs: i32) -> Option<Self::Output> {
        if rhs == 0 {
            return None;
        }
        Some(self / rhs)
    }
}
