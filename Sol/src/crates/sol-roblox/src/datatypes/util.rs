use glam::Vec3;

/**
    Formats a float the way the engine's `%.9g` datatype `toString` paths do
    (`UDim`, `UDim2`, `Vector2`, `Vector3`, `Rect`, `CFrame`): nine significant
    digits, trailing zeros stripped, `NAN` for any NaN, and lowercase `inf` /
    `-inf`. This is C `printf("%.9g")` on the float promoted to a double.
*/
pub fn format_f32_9g(value: f32) -> String {
    if value.is_nan() {
        "NAN".to_string()
    } else if value.is_infinite() {
        // Uppercase like the `NAN` spelling the same formatter emits -
        // the engine's datatype toString paths are style-consistent.
        if value.is_sign_negative() {
            "-INF".to_string()
        } else {
            "INF".to_string()
        }
    } else {
        format_general(f64::from(value), 9)
    }
}

/// C `printf` `%g` with the given significant-digit precision.
fn format_general(value: f64, precision: usize) -> String {
    let precision = precision.max(1);
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let scientific = format!("{value:.*e}", precision - 1);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("scientific float format always has an exponent");
    let exponent: i32 = exponent
        .parse()
        .expect("scientific float exponent is an integer");
    if exponent >= -4 && exponent < precision as i32 {
        let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
        trim_trailing_zeros(format!("{value:.decimals$}"))
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!(
            "{}e{sign}{:02}",
            trim_trailing_zeros(mantissa.to_string()),
            exponent.abs()
        )
    }
}

fn trim_trailing_zeros(mut text: String) -> String {
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

/**
    Formats a float the way a plain C `printf("%g")` does - six significant
    digits - which is the format the engine's `Color3` `toString` uses
    (`"%g, %g, %g"`), unlike the nine-digit `%g` paths of the vector types.
    Non-finite values follow the C runtime: lowercase `inf` / `-inf`, and
    `nan` (signed when the NaN sign bit is set).
*/
pub fn format_f32_6g(value: f32) -> String {
    if value.is_nan() {
        if value.is_sign_negative() {
            "-nan".to_string()
        } else {
            "nan".to_string()
        }
    } else if value.is_infinite() {
        if value.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        }
    } else {
        format_general(f64::from(value), 6)
    }
}

/**
    Formats a float the way Luau number formatting does: a NaN prints as
    `-nan(ind)` (or `nan(ind)` for a positive NaN), matching the `%g` output
    Roblox produces for `NumberRange` and sequence keypoints.
*/
pub fn format_f32_luau(value: f32) -> String {
    if value.is_nan() {
        if value.is_sign_negative() {
            "-nan(ind)".to_string()
        } else {
            "nan(ind)".to_string()
        }
    } else {
        value.to_string()
    }
}

/**
    Converts a Lua number into an `UDim` offset the way Roblox does, which is a
    C++ `(int32)` cast of a `double` on x86: the value is truncated toward zero,
    and NaN or out-of-range inputs produce `i32::MIN` (the `cvttsd2si`
    "integer indefinite" result) instead of saturating.
*/
pub fn offset_from_f64(value: f64) -> i32 {
    if value.is_nan() || value >= 2147483648.0 || value < -2147483648.0 {
        i32::MIN
    } else {
        value as i32
    }
}

/**
    Flushes a subnormal float to a signed zero, emulating the denormals-are-zero
    mode Roblox runs with: subnormal inputs to vector arithmetic behave as zero
    even though stored components keep their subnormal bits.
*/
pub fn flush_subnormal_f32(value: f32) -> f32 {
    if value.is_subnormal() {
        0.0f32.copysign(value)
    } else {
        value
    }
}

/**
    Normalizes a vector as `v * (1 / length)` in float arithmetic, the way
    Roblox's `Vector3::unit()` does. A zero vector produces NaN components
    (`0 * inf`), matching Roblox behavior in `CFrame.fromAxisAngle` and
    `CFrame.lookAt`.
*/
pub fn unit_vec3(v: Vec3) -> Vec3 {
    v * (1.0 / v.length())
}

/**
    Normalizes for the `.Unit` properties: a zero vector stays zero, and a
    vector whose squared length overflowed to infinity (but whose components
    are finite) is rescaled by its largest component first, so `.Unit` stays
    scale-invariant instead of collapsing to the zero vector. Non-finite
    components keep propagating NaN.
*/
pub fn unit_vec3_safe(v: Vec3) -> Vec3 {
    // G3D::Vector3::direction: x * (1 / sqrt(x*x + y*y + z*z)). A zero vector
    // gives 0 * inf = NaN components, exactly like the engine.
    let len_sq = v.length_squared();
    if len_sq.is_infinite() {
        // Squared length overflowed even though components are finite: the
        // engine's reciprocal-sqrt would collapse the vector to zero, but the
        // observed Roblox behavior (corpus w264) is scale-invariant, so
        // rescale by the largest component first.
        let max_abs = v.x.abs().max(v.y.abs()).max(v.z.abs());
        if max_abs.is_finite() && max_abs > 0.0 {
            let scaled = v / max_abs;
            return scaled * (1.0 / scaled.length_squared().sqrt());
        }
    }
    v * (1.0 / len_sq.sqrt())
}

// HACK: We round to the nearest Very Small Decimal
// to reduce writing out floating point accumulation
// errors to files (mostly relevant for xml formats)
const ROUNDING: usize = 65_536; // 2 ^ 16

pub fn round_float_decimal(value: f32) -> f32 {
    let place = ROUNDING as f32;

    // Round only the fractional part, we do not want to
    // lose any float precision in case a user for some
    // reason has very very large float numbers in files
    let whole = value.trunc();
    let fract = (value.fract() * place).round() / place;

    whole + fract
}

/**
    Wraps an intermediate integer into the signed 16-bit range, matching the
    engine's `int16` arithmetic: the low 16 bits of the two's complement value,
    reinterpreted as signed.
*/
pub fn wrap_i16(value: i64) -> i32 {
    i32::from(value as i16)
}

/**
    Converts an optional Luau number into a 16-bit integer component,
    the way Roblox constructors do it: a fraction is truncated,
    and a value outside of the 16-bit range is an error.
*/
pub fn int16_from(value: Option<f64>) -> mlua::Result<i32> {
    let value = value.unwrap_or_default().trunc();
    if value.is_finite() && value >= f64::from(i16::MIN) && value <= f64::from(i16::MAX) {
        Ok(value as i32)
    } else {
        Err(mlua::Error::RuntimeError(format!(
            "number {value} is out of range for a 16-bit integer"
        )))
    }
}

/**
    Validates the keypoint times given to a sequence constructor, the way
    Roblox constructors do it: there must be between 2 and 20 keypoints,
    ordered by time, with the first at time 0 and the last at time 1.

    The first and last times may be off from 0 and 1 by a tiny amount, since
    Roblox also allows that, and it is easy to get from float arithmetic.
*/
pub fn validate_sequence_times(kind: &str, times: &[f32]) -> mlua::Result<()> {
    const MAX_KEYPOINTS: usize = 20;
    const END_TOLERANCE: f32 = 1e-4;

    let error = |message: String| Err(mlua::Error::RuntimeError(message));
    if times.len() > MAX_KEYPOINTS {
        error(format!("{kind}.new(): table is too long."))
    } else if times.len() < 2 {
        error(format!("{kind}: requires at least 2 keypoints"))
    } else if times.windows(2).any(|pair| pair[1] < pair[0]) {
        error(format!("{kind}: all keypoints must be ordered by time"))
    } else if times[0].abs() > END_TOLERANCE {
        error(format!("{kind} must start at time=0.0"))
    } else if (times[times.len() - 1] - 1.0).abs() > END_TOLERANCE {
        error(format!("{kind} must end at time=1.0"))
    } else {
        Ok(())
    }
}
