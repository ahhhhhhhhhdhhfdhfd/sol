#![allow(clippy::items_after_statements)]

use core::fmt;
use std::ops;

use glam::{EulerRot, Mat3, Mat4, Quat, Vec3};
use mlua::{Variadic, prelude::*};
use rbx_dom_weak::types::{CFrame as DomCFrame, Matrix3 as DomMatrix3, Vector3 as DomVector3};

use sol_utils::TableBuilder;

use crate::{datatypes::util::unit_vec3, exports::LuaExportsTable};

use super::{super::*, EnumItem, Vector3};

/**
    An implementation of the [CFrame](https://create.roblox.com/docs/reference/engine/datatypes/CFrame)
    Roblox datatype, backed by [`glam::Mat4`].

    This implements all documented properties, methods & constructors of the `CFrame` class as of November 2026.
*/
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CFrame(pub Mat4);

impl CFrame {
    pub const IDENTITY: Self = Self(Mat4::IDENTITY);

    fn position(&self) -> Vec3 {
        self.0.w_axis.truncate()
    }

    fn orientation(&self) -> Mat3 {
        Mat3::from_cols(
            self.0.x_axis.truncate(),
            self.0.y_axis.truncate(),
            self.0.z_axis.truncate(),
        )
    }

    fn inverse(&self) -> Self {
        // A CFrame is a rigid transform, so Roblox inverts it as
        // (R^T, -R^T p) instead of running a general 4x4 inverse - the two
        // differ in the last float bits and the corpus pins this form
        // (cframe-axisangle-objspace).
        let r = self.orientation().transpose();
        let p = self.position();
        Self(Mat4::from_cols(
            r.x_axis.extend(0.0),
            r.y_axis.extend(0.0),
            r.z_axis.extend(0.0),
            (r * -p).extend(1.0),
        ))
    }
}

impl LuaExportsTable for CFrame {
    const EXPORT_NAME: &'static str = "CFrame";

    #[allow(clippy::too_many_lines)]
    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let cframe_angles =
            |_: &Lua, (rx, ry, rz): (f32, f32, f32)| Ok(CFrame(g3d_rotation_xyz(rx, ry, rz)));

        // NOTE: Roblox builds the rotation matrix directly from the normalized
        // axis with Rodrigues' formula in float arithmetic, which rounds
        // differently from going through a quaternion.
        let cframe_from_axis_angle = |_: &Lua, (v, r): (LuaUserDataRef<Vector3>, f32)| {
            Ok(CFrame(mat4_from_axis_angle(unit_vec3(v.0), r)))
        };

        let cframe_from_euler_angles_xyz =
            |_: &Lua, (rx, ry, rz): (f32, f32, f32)| Ok(CFrame(g3d_rotation_xyz(rx, ry, rz)));

        let cframe_from_euler_angles_yxz =
            |_: &Lua, (rx, ry, rz): (f32, f32, f32)| Ok(CFrame(g3d_rotation_yxz(rx, ry, rz)));

        let cframe_from_matrix = |_: &Lua,
                                  (pos, rx, ry, rz): (
            LuaUserDataRef<Vector3>,
            LuaUserDataRef<Vector3>,
            LuaUserDataRef<Vector3>,
            Option<LuaUserDataRef<Vector3>>,
        )| {
            Ok(CFrame(Mat4::from_cols(
                rx.0.extend(0.0),
                ry.0.extend(0.0),
                rz.map_or_else(|| direction(rx.0.cross(ry.0)), |r| r.0)
                    .extend(0.0),
                pos.0.extend(1.0),
            )))
        };

        let cframe_from_orientation =
            |_: &Lua, (rx, ry, rz): (f32, f32, f32)| Ok(CFrame(g3d_rotation_yxz(rx, ry, rz)));

        let cframe_look_at = |_: &Lua,
                              (from, to, up): (
            LuaUserDataRef<Vector3>,
            LuaUserDataRef<Vector3>,
            Option<LuaUserDataRef<Vector3>>,
        )| {
            Ok(CFrame(look_at(
                from.0,
                to.0,
                up.as_deref().unwrap_or(&Vector3(Vec3::Y)).0,
            )))
        };

        let cframe_look_along = |_: &Lua,
                                 (at, direction, up): (
            LuaUserDataRef<Vector3>,
            LuaUserDataRef<Vector3>,
            Option<LuaUserDataRef<Vector3>>,
        )| {
            Ok(CFrame(look_at(
                at.0,
                at.0 + direction.0,
                up.as_deref().unwrap_or(&Vector3(Vec3::Y)).0,
            )))
        };

        let cframe_from_rotation_between_vectors =
            |_: &Lua, (from, to): (LuaUserDataRef<Vector3>, LuaUserDataRef<Vector3>)| {
                Ok(CFrame(Mat4::from_quat(Quat::from_rotation_arc(
                    unit_vec3(from.0),
                    unit_vec3(to.0),
                ))))
            };

        let cframe_from_euler_angles =
            |_: &Lua, (rx, ry, rz, order): (f32, f32, f32, Option<EnumItem>)| {
                let order = match &order {
                    None => "XYZ",
                    Some(e) if e.parent.desc.name == "RotationOrder" => e.name.as_str(),
                    Some(_) => {
                        return Err(LuaError::RuntimeError(
                            "Expected argument #4 to be an Enum.RotationOrder".to_string(),
                        ));
                    }
                };
                // glam's `from_euler` consumes the angles in the order named by the
                // variant, so each axis angle is routed to its matching slot.
                let cframe = match order {
                    "XYZ" => CFrame(g3d_rotation_xyz(rx, ry, rz)),
                    "XZY" => CFrame(Mat4::from_euler(EulerRot::XZY, rx, rz, ry)),
                    "YXZ" => CFrame(g3d_rotation_yxz(rx, ry, rz)),
                    "YZX" => CFrame(Mat4::from_euler(EulerRot::YZX, ry, rz, rx)),
                    "ZXY" => CFrame(Mat4::from_euler(EulerRot::ZXY, rz, rx, ry)),
                    "ZYX" => CFrame(Mat4::from_euler(EulerRot::ZYX, rz, ry, rx)),
                    _ => {
                        return Err(LuaError::RuntimeError(format!(
                            "Invalid Enum.RotationOrder '{order}'"
                        )));
                    }
                };
                Ok(cframe)
            };

        // Dynamic args constructor
        type ArgsPos = LuaUserDataRef<Vector3>;
        type ArgsPosLookAt = (LuaUserDataRef<Vector3>, LuaUserDataRef<Vector3>);
        type ArgsLook = (
            LuaUserDataRef<Vector3>,
            LuaUserDataRef<Vector3>,
            Option<LuaUserDataRef<Vector3>>,
        );

        type ArgsPosXYZ = (f32, f32, f32);
        type ArgsPosXYZQuat = (f32, f32, f32, f32, f32, f32, f32);
        type ArgsMatrix = (f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32);

        let cframe_new = |lua: &Lua, args: LuaMultiValue| match args.len() {
            0 => Ok(CFrame(Mat4::IDENTITY)),

            1 => match ArgsPos::from_lua_multi(args, lua) {
                Ok(pos) => Ok(CFrame(Mat4::from_translation(pos.0))),
                Err(err) => Err(err),
            },

            2 => match ArgsPosLookAt::from_lua_multi(args, lua) {
                Ok((pos, look_at_pos)) => Ok(CFrame(look_at(pos.0, look_at_pos.0, Vec3::Y))),
                Err(err) => Err(err),
            },

            3 => {
                if let Ok((from, to, up)) = ArgsLook::from_lua_multi(args.clone(), lua) {
                    Ok(CFrame(look_at(
                        from.0,
                        to.0,
                        up.as_deref().unwrap_or(&Vector3(Vec3::Y)).0,
                    )))
                } else if let Ok((x, y, z)) = ArgsPosXYZ::from_lua_multi(args, lua) {
                    Ok(CFrame(Mat4::from_translation(Vec3::new(x, y, z))))
                } else {
                    // TODO: Make this error message better
                    Err(LuaError::RuntimeError(
                        "Invalid arguments to constructor".to_string(),
                    ))
                }
            }

            7 => match ArgsPosXYZQuat::from_lua_multi(args, lua) {
                Ok((x, y, z, qx, qy, qz, qw)) => Ok(CFrame(Mat4::from_rotation_translation(
                    Quat::from_array([qx, qy, qz, qw]),
                    Vec3::new(x, y, z),
                ))),
                Err(err) => Err(err),
            },

            12 => match ArgsMatrix::from_lua_multi(args, lua) {
                Ok((x, y, z, r00, r01, r02, r10, r11, r12, r20, r21, r22)) => {
                    Ok(CFrame(Mat4::from_cols_array_2d(&[
                        [r00, r10, r20, 0.0],
                        [r01, r11, r21, 0.0],
                        [r02, r12, r22, 0.0],
                        [x, y, z, 1.0],
                    ])))
                }
                Err(err) => Err(err),
            },

            _ => Err(LuaError::RuntimeError(format!(
                "Invalid number of arguments: expected 0, 1, 2, 3, 7, or 12, got {}",
                args.len()
            ))),
        };

        TableBuilder::new(lua)?
            .with_function("Angles", cframe_angles)?
            .with_value("identity", CFrame(Mat4::IDENTITY))?
            .with_function("fromAxisAngle", cframe_from_axis_angle)?
            .with_function("fromEulerAngles", cframe_from_euler_angles)?
            .with_function("fromEulerAnglesXYZ", cframe_from_euler_angles_xyz)?
            .with_function("fromEulerAnglesYXZ", cframe_from_euler_angles_yxz)?
            .with_function("fromMatrix", cframe_from_matrix)?
            .with_function("fromOrientation", cframe_from_orientation)?
            .with_function(
                "fromRotationBetweenVectors",
                cframe_from_rotation_between_vectors,
            )?
            .with_function("lookAlong", cframe_look_along)?
            .with_function("lookAt", cframe_look_at)?
            .with_function("new", cframe_new)?
            .build_readonly()
    }
}

impl LuaUserData for CFrame {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Position", |_, this| Ok(Vector3(this.position())));
        fields.add_field_method_get("Rotation", |_, this| {
            Ok(CFrame(Mat4::from_cols(
                this.0.x_axis,
                this.0.y_axis,
                this.0.z_axis,
                Vec3::ZERO.extend(1.0),
            )))
        });
        fields.add_field_method_get("X", |_, this| Ok(this.position().x));
        fields.add_field_method_get("Y", |_, this| Ok(this.position().y));
        fields.add_field_method_get("Z", |_, this| Ok(this.position().z));
        fields.add_field_method_get("XVector", |_, this| Ok(Vector3(this.orientation().x_axis)));
        fields.add_field_method_get("YVector", |_, this| Ok(Vector3(this.orientation().y_axis)));
        fields.add_field_method_get("ZVector", |_, this| Ok(Vector3(this.orientation().z_axis)));
        fields.add_field_method_get("RightVector", |_, this| {
            Ok(Vector3(this.orientation().x_axis))
        });
        fields.add_field_method_get("UpVector", |_, this| Ok(Vector3(this.orientation().y_axis)));
        fields.add_field_method_get("LookVector", |_, this| {
            Ok(Vector3(-this.orientation().z_axis))
        });
    }

    #[allow(clippy::too_many_lines)]
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Methods
        methods.add_method("AngleBetween", |_, this, other: LuaUserDataRef<CFrame>| {
            // 2*acos(|dot|) of the orientation quaternions, range [0, pi].
            // The dot product is accumulated in double and the angle is
            // doubled before rounding back to float, as the engine does.
            let a = Quat::from_mat4(&this.0);
            let b = Quat::from_mat4(&other.0);
            let dot = f64::from(a.x) * f64::from(b.x)
                + f64::from(a.y) * f64::from(b.y)
                + f64::from(a.z) * f64::from(b.z)
                + f64::from(a.w) * f64::from(b.w);
            Ok((2.0 * dot.abs().clamp(-1.0, 1.0).acos()) as f32)
        });
        methods.add_method("Inverse", |_, this, ()| Ok(this.inverse()));
        methods.add_method(
            "Lerp",
            |_, this, (goal, alpha): (LuaUserDataRef<CFrame>, f32)| {
                // G3D::CoordinateFrame::lerp (CoordinateFrame.cpp:370) returns
                // the endpoints untouched before doing any interpolation.
                if alpha == 1.0 {
                    return Ok(*goal);
                }
                if alpha == 0.0 {
                    return Ok(*this);
                }
                // G3D::CoordinateFrame::lerp converts the rotation matrix to a
                // G3D::Quat, slerps it (with a 0.05 linear-interpolation
                // threshold), converts back with c = 2, and lerps the
                // translation as `a * (1 - alpha) + b * alpha`. glam differs in
                // every step of that chain, so it is transcribed here.
                let rotation = quat_to_mat3(quat_slerp(
                    quat_from_mat3(this.orientation()),
                    quat_from_mat3(goal.orientation()),
                    alpha,
                ));
                let translation = this.position() * (1.0 - alpha) + goal.position() * alpha;
                Ok(CFrame(Mat4::from_cols(
                    rotation.x_axis.extend(0.0),
                    rotation.y_axis.extend(0.0),
                    rotation.z_axis.extend(0.0),
                    translation.extend(1.0),
                )))
            },
        );
        methods.add_method("Orthonormalize", |_, this, ()| {
            // G3D::Matrix3::orthonormalize (Matrix3.cpp:761) is column
            // Gram-Schmidt in column order 0, 1, 2. A quaternion projection
            // agrees only for matrices that are already orthonormal.
            let mut m = this.orientation();
            m.x_axis *= 1.0 / m.x_axis.length();
            let dot0 = m.x_axis.dot(m.y_axis);
            m.y_axis -= m.x_axis * dot0;
            m.y_axis *= 1.0 / m.y_axis.length();
            let dot1 = m.y_axis.dot(m.z_axis);
            let dot0 = m.x_axis.dot(m.z_axis);
            m.z_axis -= m.x_axis * dot0 + m.y_axis * dot1;
            m.z_axis *= 1.0 / m.z_axis.length();
            Ok(CFrame(Mat4::from_cols(
                m.x_axis.extend(0.0),
                m.y_axis.extend(0.0),
                m.z_axis.extend(0.0),
                this.0.w_axis,
            )))
        });
        methods.add_method(
            "ToWorldSpace",
            |_, this, rhs: Variadic<LuaUserDataRef<CFrame>>| {
                Ok(rhs
                    .into_iter()
                    .map(|cf| *this * *cf)
                    .collect::<Variadic<_>>())
            },
        );
        methods.add_method(
            "ToObjectSpace",
            |_, this, rhs: Variadic<LuaUserDataRef<CFrame>>| {
                let inverse = this.inverse();
                Ok(rhs
                    .into_iter()
                    .map(|cf| inverse * *cf)
                    .collect::<Variadic<_>>())
            },
        );
        methods.add_method(
            "PointToWorldSpace",
            |_, this, rhs: Variadic<LuaUserDataRef<Vector3>>| {
                Ok(rhs
                    .into_iter()
                    .map(|v3| *this * *v3)
                    .collect::<Variadic<_>>())
            },
        );
        methods.add_method(
            "PointToObjectSpace",
            |_, this, rhs: Variadic<LuaUserDataRef<Vector3>>| {
                // G3D::CoordinateFrame::pointToObjectSpace (CoordinateFrame.h:195)
                // subtracts the translation first and then multiplies by the
                // transposed rotation. That rounds differently from
                // inverse() * point, and the corpus pin cframe-axisangle-objspace
                // is bit-exactly this form.
                let rotation = this.orientation();
                let position = this.position();
                Ok(rhs
                    .into_iter()
                    .map(|v3| {
                        let p = v3.0 - position;
                        Vector3(Vec3::new(
                            rotation.x_axis.dot(p),
                            rotation.y_axis.dot(p),
                            rotation.z_axis.dot(p),
                        ))
                    })
                    .collect::<Variadic<_>>())
            },
        );
        methods.add_method(
            "VectorToWorldSpace",
            |_, this, rhs: Variadic<LuaUserDataRef<Vector3>>| {
                let result = *this - Vector3(this.position());
                Ok(rhs
                    .into_iter()
                    .map(|v3| result * *v3)
                    .collect::<Variadic<_>>())
            },
        );
        methods.add_method(
            "VectorToObjectSpace",
            |_, this, rhs: Variadic<LuaUserDataRef<Vector3>>| {
                let inverse = this.inverse();
                let result = inverse - Vector3(inverse.position());
                Ok(rhs
                    .into_iter()
                    .map(|v3| result * *v3)
                    .collect::<Variadic<_>>())
            },
        );
        #[rustfmt::skip]
        methods.add_method("GetComponents", |_, this, ()| {
            let pos = this.position();
            let transposed = this.orientation().transpose();
            Ok((
                pos.x,               pos.y,                 pos.z,
                transposed.x_axis.x, transposed.x_axis.y,   transposed.x_axis.z,
                transposed.y_axis.x, transposed.y_axis.y,   transposed.y_axis.z,
                transposed.z_axis.x, transposed.z_axis.y,   transposed.z_axis.z,
            ))
        });
        methods.add_method("ToEulerAnglesXYZ", |_, this, ()| {
            Ok(euler_xyz_from_mat3(this.orientation()))
        });
        methods.add_method("ToEulerAnglesYXZ", |_, this, ()| {
            Ok(euler_yxz_from_mat3(this.orientation()))
        });
        methods.add_method("ToOrientation", |_, this, ()| {
            Ok(euler_yxz_from_mat3(this.orientation()))
        });
        methods.add_method("ToEulerAngles", |_, this, order: Option<EnumItem>| {
            let order = match &order {
                None => "XYZ",
                Some(e) if e.parent.desc.name == "RotationOrder" => e.name.as_str(),
                Some(_) => {
                    return Err(LuaError::RuntimeError(
                        "Expected argument #1 to be an Enum.RotationOrder".to_string(),
                    ));
                }
            };
            // Roblox extracts the middle angle with `asin` of a matrix element
            // (which merges the other two angles at gimbal lock); the XYZ and
            // YXZ orders use that extraction directly on the rotation matrix.
            if order == "XYZ" {
                return Ok(euler_xyz_from_mat3(this.orientation()));
            }
            if order == "YXZ" {
                return Ok(euler_yxz_from_mat3(this.orientation()));
            }
            // glam returns the angles in the variant's named order - the bindings
            // below name each by its axis so we can re-emit them as (rx, ry, rz).
            let quat = Quat::from_mat4(&this.0);
            let angles = match order {
                "XYZ" => {
                    let (x, y, z) = quat.to_euler(EulerRot::XYZ);
                    (x, y, z)
                }
                "XZY" => {
                    let (x, z, y) = quat.to_euler(EulerRot::XZY);
                    (x, y, z)
                }
                "YXZ" => {
                    let (y, x, z) = quat.to_euler(EulerRot::YXZ);
                    (x, y, z)
                }
                "YZX" => {
                    let (y, z, x) = quat.to_euler(EulerRot::YZX);
                    (x, y, z)
                }
                "ZXY" => {
                    let (z, x, y) = quat.to_euler(EulerRot::ZXY);
                    (x, y, z)
                }
                "ZYX" => {
                    let (z, y, x) = quat.to_euler(EulerRot::ZYX);
                    (x, y, z)
                }
                _ => {
                    return Err(LuaError::RuntimeError(format!(
                        "Invalid Enum.RotationOrder '{order}'"
                    )));
                }
            };
            Ok(angles)
        });
        methods.add_method("ToAxisAngle", |_, this, ()| {
            Ok(axis_angle_from_mat3(this.orientation()))
        });
        methods.add_method(
            "FuzzyEq",
            |_, this, (other, epsilon): (LuaUserDataRef<CFrame>, Option<f32>)| {
                // G3D::CoordinateFrame::fuzzyEq (CoordinateFrame.cpp:124) runs
                // every rotation and translation component through the double
                // G3D::fuzzyEq, whose epsilon scales with |first argument| + 1
                // (g3dmath.h:752) - and the engine passes the *other* CFrame
                // first. This is not a symmetric absolute comparison.
                let epsilon = f64::from(epsilon.unwrap_or(1e-5));
                let fuzzy = |a: f32, b: f32| {
                    let (a, b) = (f64::from(a), f64::from(b));
                    let aa = a.abs() + 1.0;
                    let eps = if aa == f64::INFINITY {
                        epsilon
                    } else {
                        epsilon * aa
                    };
                    a == b || (a - b).abs() <= eps
                };
                let lhs = [other.0.x_axis, other.0.y_axis, other.0.z_axis, other.0.w_axis];
                let rhs = [this.0.x_axis, this.0.y_axis, this.0.z_axis, this.0.w_axis];
                Ok(lhs.iter().zip(rhs.iter()).all(|(a, b)| {
                    fuzzy(a.x, b.x) && fuzzy(a.y, b.y) && fuzzy(a.z, b.z)
                }))
            },
        );
        // Metamethods
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
        methods.add_meta_method(LuaMetaMethod::Mul, |lua, this, rhs: LuaValue| {
            if let LuaValue::UserData(ud) = &rhs {
                if let Ok(cf) = ud.borrow::<CFrame>() {
                    return lua.create_userdata(*this * *cf);
                } else if let Ok(vec) = ud.borrow::<Vector3>() {
                    return lua.create_userdata(*this * *vec);
                }
            }
            Err(LuaError::FromLuaConversionError {
                from: rhs.type_name(),
                to: "userdata".to_string(),
                message: Some(format!(
                    "Expected CFrame or Vector3, got {}",
                    rhs.type_name()
                )),
            })
        });
        methods.add_meta_method(
            LuaMetaMethod::Add,
            |_, this, vec: LuaUserDataRef<Vector3>| Ok(*this + *vec),
        );
        methods.add_meta_method(
            LuaMetaMethod::Sub,
            |_, this, vec: LuaUserDataRef<Vector3>| Ok(*this - *vec),
        );
    }
}

impl fmt::Display for CFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pos = self.position();
        let transposed = self.orientation().transpose();
        write!(
            f,
            "{}, {}, {}, {}",
            Vector3(pos),
            Vector3(transposed.x_axis),
            Vector3(transposed.y_axis),
            Vector3(transposed.z_axis)
        )
    }
}

impl ops::Mul for CFrame {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self::Output {
        CFrame(self.0 * rhs.0)
    }
}

impl ops::Mul<Vector3> for CFrame {
    type Output = Vector3;
    fn mul(self, rhs: Vector3) -> Self::Output {
        Vector3(self.0.project_point3(rhs.0))
    }
}

impl ops::Add<Vector3> for CFrame {
    type Output = Self;
    fn add(self, rhs: Vector3) -> Self::Output {
        CFrame(Mat4::from_cols(
            self.0.x_axis,
            self.0.y_axis,
            self.0.z_axis,
            self.0.w_axis + rhs.0.extend(0.0),
        ))
    }
}

impl ops::Sub<Vector3> for CFrame {
    type Output = Self;
    fn sub(self, rhs: Vector3) -> Self::Output {
        CFrame(Mat4::from_cols(
            self.0.x_axis,
            self.0.y_axis,
            self.0.z_axis,
            self.0.w_axis - rhs.0.extend(0.0),
        ))
    }
}

impl From<DomCFrame> for CFrame {
    fn from(v: DomCFrame) -> Self {
        let transposed = v.orientation.transpose();
        CFrame(Mat4::from_cols(
            Vector3::from(transposed.x).0.extend(0.0),
            Vector3::from(transposed.y).0.extend(0.0),
            Vector3::from(transposed.z).0.extend(0.0),
            Vector3::from(v.position).0.extend(1.0),
        ))
    }
}

impl From<CFrame> for DomCFrame {
    fn from(v: CFrame) -> Self {
        let transposed = v.orientation().transpose();
        DomCFrame {
            position: DomVector3::from(Vector3(v.position())),
            orientation: DomMatrix3::new(
                DomVector3::from(Vector3(transposed.x_axis)),
                DomVector3::from(Vector3(transposed.y_axis)),
                DomVector3::from(Vector3(transposed.z_axis)),
            ),
        }
    }
}

/**
    Builds a rotation matrix from an already-normalized axis and an angle with
    Rodrigues' formula, entry by entry in float arithmetic — the same values
    Roblox's `CFrame.fromAxisAngle` produces.
*/
fn mat4_from_axis_angle(axis: Vec3, angle: f32) -> Mat4 {
    let (x, y, z) = (axis.x, axis.y, axis.z);
    let c = angle.cos();
    let s = angle.sin();
    let t = 1.0 - c;

    let xx = t * (x * x);
    let yy = t * (y * y);
    let zz = t * (z * z);
    let xy = t * (x * y);
    let xz = t * (x * z);
    let yz = t * (y * z);
    let sx = s * x;
    let sy = s * y;
    let sz = s * z;

    // Columns are the rotated axes: (M00, M10, M20), (M01, M11, M21), (M02, M12, M22).
    Mat4::from_cols(
        Vec3::new(xx + c, xy + sz, xz - sy).extend(0.0),
        Vec3::new(xy - sz, yy + c, yz + sx).extend(0.0),
        Vec3::new(xz + sy, yz - sx, zz + c).extend(0.0),
        Vec3::ZERO.extend(1.0),
    )
}

/**
    Extracts (rx, ry, rz) in intrinsic XYZ order from a rotation matrix the way
    Roblox does: `ry` comes from `asin` of the [0][2] element, and at gimbal
    lock the X angle absorbs the Z angle.
*/
fn euler_xyz_from_mat3(m: Mat3) -> (f32, f32, f32) {
    // m.z_axis.x is M[0][2] == sin(ry); m.y_axis.z is M[2][1]; m.y_axis.y is M[1][1].
    let ry = m.z_axis.x.clamp(-1.0, 1.0).asin();
    if m.z_axis.x.abs() < 1.0 {
        let rx = (-m.z_axis.y).atan2(m.z_axis.z);
        let rz = (-m.y_axis.x).atan2(m.x_axis.x);
        (rx, ry, rz)
    } else {
        let rx = m.y_axis.z.atan2(m.y_axis.y);
        (rx, ry, 0.0)
    }
}

/**
    Extracts (rx, ry, rz) in intrinsic YXZ order from a rotation matrix:
    `rx` comes from `asin` of the negated [1][2] element, and at gimbal lock
    the Y angle absorbs the Z angle.
*/
fn euler_yxz_from_mat3(m: Mat3) -> (f32, f32, f32) {
    // m.z_axis.y is M[1][2] == -sin(rx).
    let rx = (-m.z_axis.y).clamp(-1.0, 1.0).asin();
    if m.z_axis.y.abs() < 1.0 {
        let ry = m.z_axis.x.atan2(m.z_axis.z);
        let rz = m.x_axis.y.atan2(m.y_axis.y);
        (rx, ry, rz)
    } else {
        let ry = (-m.x_axis.z).atan2(m.x_axis.x);
        (rx, ry, 0.0)
    }
}

/**
    Converts a rotation matrix to (axis, angle) the way Roblox does: the angle
    comes from `acos` of the clamped half-trace, the axis from the
    antisymmetric part normally, and from the diagonal at 180 degrees where
    the antisymmetric part vanishes.
*/
fn axis_angle_from_mat3(m: Mat3) -> (Vector3, f32) {
    let trace = m.x_axis.x + m.y_axis.y + m.z_axis.z;
    let cos_angle = ((trace - 1.0) * 0.5).clamp(-1.0, 1.0);
    let angle = cos_angle.acos();

    if angle == 0.0 {
        return (Vector3(Vec3::X), angle);
    }

    // At (or extremely near) pi the sine vanishes, so recover the axis from
    // the symmetric diagonal entries instead, largest component first.
    if angle > core::f32::consts::PI - 1e-4 {
        let (xx, yy, zz) = (m.x_axis.x, m.y_axis.y, m.z_axis.z);
        let axis = if xx >= yy && xx >= zz {
            let ax = ((1.0 + xx) * 0.5).max(0.0).sqrt();
            let ay = if ax == 0.0 { 0.0 } else { (m.x_axis.y + m.y_axis.x) / (4.0 * ax) };
            let az = if ax == 0.0 { 0.0 } else { (m.x_axis.z + m.z_axis.x) / (4.0 * ax) };
            Vec3::new(ax, ay, az)
        } else if yy >= zz {
            let ay = ((1.0 + yy) * 0.5).max(0.0).sqrt();
            let ax = if ay == 0.0 { 0.0 } else { (m.x_axis.y + m.y_axis.x) / (4.0 * ay) };
            let az = if ay == 0.0 { 0.0 } else { (m.y_axis.z + m.z_axis.y) / (4.0 * ay) };
            Vec3::new(ax, ay, az)
        } else {
            let az = ((1.0 + zz) * 0.5).max(0.0).sqrt();
            let ax = if az == 0.0 { 0.0 } else { (m.x_axis.z + m.z_axis.x) / (4.0 * az) };
            let ay = if az == 0.0 { 0.0 } else { (m.y_axis.z + m.z_axis.y) / (4.0 * az) };
            Vec3::new(ax, ay, az)
        };
        return (Vector3(unit_vec3(axis)), angle);
    }

    let axis = Vec3::new(
        m.y_axis.z - m.z_axis.y,
        m.z_axis.x - m.x_axis.z,
        m.x_axis.y - m.y_axis.x,
    ) * (0.5 / angle.sin());
    (Vector3(axis), angle)
}

/**
    Creates a matrix at the position `from`, looking towards `to`.

    When looking straight along `up` there is no right vector to pick, so the
    X axis and then the Y axis are tried as `up` instead, the same as Roblox.

    [`glam`] does provide functions such as [`look_at_lh`], [`look_at_rh`] and more but
    they all create view matrices for camera transforms which is not what we want here.
*/
fn look_at(from: Vec3, to: Vec3, up: Vec3) -> Mat4 {
    // G3D::CoordinateFrame::lookAt (CoordinateFrame.cpp:341): normalize up,
    // swap it for X (then Y) when the look direction is within ~8 degrees of
    // it, orthogonalize up against look, then build z = -look, x = -(z x up),
    // y = z x x.
    let mut up = direction(up);
    let look = direction(to - from);
    if up.dot(look).abs() > 0.99 {
        up = Vec3::X;
        if up.dot(look).abs() > 0.99 {
            up = Vec3::Y;
        }
    }
    up -= look * look.dot(up);
    up = unitize(up);
    let z = -look;
    let x = unitize(-z.cross(up));
    let y = z.cross(x);

    Mat4::from_cols(
        x.extend(0.0),
        y.extend(0.0),
        z.extend(0.0),
        from.extend(1.0),
    )
}

/**
    Normalizes as G3D::Vector3::direction does: `x * (1 / sqrt(x.x + y.y + z.z))`,
    not `x * (1 / length())` - the two round differently and the engine's
    `Unit`, `lookAt` and quaternion paths all use this form.
*/
fn direction(v: Vec3) -> Vec3 {
    v * (1.0 / v.length_squared().sqrt())
}

/**
    G3D::Vector3::unitize: reciprocal-multiply normalization that zeroes a
    vector shorter than the tolerance instead of producing NaN.
*/
fn unitize(v: Vec3) -> Vec3 {
    let len = v.length();
    if len > 1e-6 {
        v * (1.0 / len)
    } else {
        Vec3::ZERO
    }
}

/**
    G3D::aCos: clamps into [0, pi], returning 0 for inputs >= 1 and pi for
    inputs <= -1 (a NaN input falls into the last branch and returns pi).
*/
fn g3d_acos(value: f64) -> f64 {
    if -1.0 < value {
        if value < 1.0 {
            value.acos()
        } else {
            0.0
        }
    } else {
        core::f64::consts::PI
    }
}

/**
    RBX::Quaternion::Quaternion(const Matrix3&) - the engine's matrix-to-
    quaternion conversion, returned as [x, y, z, w]. Transcribed branch for
    branch because the float rounding is part of the CFrame:Lerp pin.
*/
#[allow(clippy::many_single_char_names)]
fn quat_from_mat3(m: Mat3) -> [f32; 4] {
    let (m00, m11, m22) = (m.x_axis.x, m.y_axis.y, m.z_axis.z);
    // Matrix3 indexes rows: rot[row][col] is the `col` axis's `row` component.
    let tr = m00 + m11 + m22;
    if tr > 0.0 {
        let mut s = (tr + 1.0).sqrt();
        let w = s * 0.5;
        s = 0.5 / s;
        let x = (m.y_axis.z - m.z_axis.y) * s;
        let y = (m.z_axis.x - m.x_axis.z) * s;
        let z = (m.x_axis.y - m.y_axis.x) * s;
        [x, y, z, w]
    } else if m00 > m11 && m00 > m22 {
        let mut s = -(1.0 + m00 - m11 - m22).sqrt();
        let x = s * 0.5;
        s = 0.5 / s;
        let y = (m.x_axis.y + m.y_axis.x) * s;
        let z = (m.x_axis.z + m.z_axis.x) * s;
        let w = (m.y_axis.z - m.z_axis.y) * s;
        [x, y, z, w]
    } else if m11 > m22 {
        let mut s = -(1.0 + m11 - m00 - m22).sqrt();
        let y = s * 0.5;
        s = 0.5 / s;
        let x = (m.x_axis.y + m.y_axis.x) * s;
        let z = (m.y_axis.z + m.z_axis.y) * s;
        let w = (m.z_axis.x - m.x_axis.z) * s;
        [x, y, z, w]
    } else {
        let mut s = -(1.0 + m22 - m00 - m11).sqrt();
        let z = s * 0.5;
        s = 0.5 / s;
        let x = (m.x_axis.z + m.z_axis.x) * s;
        let y = (m.y_axis.z + m.z_axis.y) * s;
        let w = (m.x_axis.y - m.y_axis.x) * s;
        [x, y, z, w]
    }
}

/// `q0 * s0 + q1 * s1` component-wise, the engine's slerp blend.
fn quat_blend(q0: [f32; 4], s0: f32, q1: [f32; 4], s1: f32) -> [f32; 4] {
    [
        q0[0] * s0 + q1[0] * s1,
        q0[1] * s0 + q1[1] * s1,
        q0[2] * s0 + q1[2] * s1,
        q0[3] * s0 + q1[3] * s1,
    ]
}

/// Component-wise `q / s`, the engine's final slerp division.
fn quat_div(q: [f32; 4], s: f32) -> [f32; 4] {
    [q[0] / s, q[1] / s, q[2] / s, q[3] / s]
}

/// G3D::Quat::dot in the engine's summation order.
fn quat_dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    (a[0] * b[0]) + (a[1] * b[1]) + (a[2] * b[2]) + (a[3] * b[3])
}

/**
    G3D::Quat::slerp with the engine's 0.05 threshold: spherical blend above
    it, normalized linear below.
*/
fn quat_slerp(q0: [f32; 4], mut q1: [f32; 4], alpha: f32) -> [f32; 4] {
    let mut cosphi = quat_dot(q0, q1);
    if cosphi < 0.0 {
        q1 = [-q1[0], -q1[1], -q1[2], -q1[3]];
        cosphi = -cosphi;
    }
    let phi = g3d_acos(f64::from(cosphi)) as f32;
    if phi >= 0.05 {
        let scale0 = ((1.0 - alpha) * phi).sin();
        let scale1 = (alpha * phi).sin();
        quat_div(quat_blend(q0, scale0, q1, scale1), phi.sin())
    } else {
        let blended = quat_blend(q0, 1.0 - alpha, q1, alpha);
        quat_div(blended, quat_dot(blended, blended).sqrt())
    }
}

/**
    RBX::Quaternion::toRotationMatrix - the engine's quaternion-to-matrix
    conversion with c = 2, returned as rotation columns.
*/
#[allow(clippy::many_single_char_names)]
fn quat_to_mat3([x, y, z, w]: [f32; 4]) -> Mat3 {
    let c = 2.0f32;
    let xc = x * c;
    let yc = y * c;
    let zc = z * c;
    let xx = x * xc;
    let xy = x * yc;
    let xz = x * zc;
    let wx = w * xc;
    let wy = w * yc;
    let wz = w * zc;
    let yy = y * yc;
    let yz = y * zc;
    let zz = z * zc;
    // mat[] is written in row-major order; columns are gathered back below.
    let m00 = 1.0 - (yy + zz);
    let m01 = xy - wz;
    let m02 = xz + wy;
    let m10 = xy + wz;
    let m11 = 1.0 - (xx + zz);
    let m12 = yz - wx;
    let m20 = xz - wy;
    let m21 = yz + wx;
    let m22 = 1.0 - (xx + yy);
    Mat3::from_cols(
        Vec3::new(m00, m10, m20),
        Vec3::new(m01, m11, m21),
        Vec3::new(m02, m12, m22),
    )
}

/**
    Multiplies two row-major 3x3 matrices the way G3D::Matrix3::operator*
    does (Matrix3.cpp:201): three products summed left to right.
*/
fn mul3(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0f32; 3]; 3];
    for (row, out_row) in out.iter_mut().enumerate() {
        for (col, out_cell) in out_row.iter_mut().enumerate() {
            *out_cell = a[row][0] * b[0][col] + a[row][1] * b[1][col] + a[row][2] * b[2][col];
        }
    }
    out
}

/// A row-major G3D rotation matrix as a CFrame matrix.
fn mat4_from_rows(rows: [[f32; 3]; 3]) -> Mat4 {
    Mat4::from_cols(
        Vec3::new(rows[0][0], rows[1][0], rows[2][0]).extend(0.0),
        Vec3::new(rows[0][1], rows[1][1], rows[2][1]).extend(0.0),
        Vec3::new(rows[0][2], rows[1][2], rows[2][2]).extend(0.0),
        Vec3::ZERO.extend(1.0),
    )
}

/**
    Rotation matrix exactly as G3D::Matrix3::fromEulerAnglesXYZ builds it
    (Matrix3.cpp:1484): elementary matrices with float trig, composed
    X * (Y * Z) with the engine's left-to-right products.
*/
fn g3d_rotation_xyz(rx: f32, ry: f32, rz: f32) -> Mat4 {
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    let x = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let y = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let z = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mat4_from_rows(mul3(x, mul3(y, z)))
}

/**
    Rotation matrix exactly as G3D::Matrix3::fromEulerAnglesYXZ builds it
    (Matrix3.cpp:1525): this path computes its trig in double (plain
    `cos`/`sin` on the promoted float) and rounds on store, then composes
    Y * (X * Z).
*/
fn g3d_rotation_yxz(rx: f32, ry: f32, rz: f32) -> Mat4 {
    let (sy, cy) = (f64::from(ry).sin() as f32, f64::from(ry).cos() as f32);
    let (sx, cx) = (f64::from(rx).sin() as f32, f64::from(rx).cos() as f32);
    let (sz, cz) = (f64::from(rz).sin() as f32, f64::from(rz).cos() as f32);
    let y = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let x = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let z = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mat4_from_rows(mul3(y, mul3(x, z)))
}

#[cfg(test)]
mod cframe_test {
    use glam::{Mat4, Vec3};
    use rbx_dom_weak::types::{CFrame as DomCFrame, Matrix3 as DomMatrix3, Vector3 as DomVector3};

    use super::CFrame;

    #[test]
    fn dom_cframe_from_cframe() {
        let dom_cframe = DomCFrame::new(
            DomVector3::new(1.0, 2.0, 3.0),
            DomMatrix3::new(
                DomVector3::new(1.0, 2.0, 3.0),
                DomVector3::new(1.0, 2.0, 3.0),
                DomVector3::new(1.0, 2.0, 3.0),
            ),
        );

        let cframe = CFrame(Mat4::from_cols(
            Vec3::new(1.0, 1.0, 1.0).extend(0.0),
            Vec3::new(2.0, 2.0, 2.0).extend(0.0),
            Vec3::new(3.0, 3.0, 3.0).extend(0.0),
            Vec3::new(1.0, 2.0, 3.0).extend(1.0),
        ));

        assert_eq!(CFrame::from(dom_cframe), cframe);
    }

    #[test]
    fn cframe_from_dom_cframe() {
        let cframe = CFrame(Mat4::from_cols(
            Vec3::new(1.0, 2.0, 3.0).extend(0.0),
            Vec3::new(1.0, 2.0, 3.0).extend(0.0),
            Vec3::new(1.0, 2.0, 3.0).extend(0.0),
            Vec3::new(1.0, 2.0, 3.0).extend(1.0),
        ));

        let dom_cframe = DomCFrame::new(
            DomVector3::new(1.0, 2.0, 3.0),
            DomMatrix3::new(
                DomVector3::new(1.0, 1.0, 1.0),
                DomVector3::new(2.0, 2.0, 2.0),
                DomVector3::new(3.0, 3.0, 3.0),
            ),
        );

        assert_eq!(DomCFrame::from(cframe), dom_cframe);
    }
}
