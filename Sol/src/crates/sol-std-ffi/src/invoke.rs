//! Argument marshalling and the bounded typed-call dispatch used by
//! `Library:get`.
//!
//! The dispatch collapses every integer-like argument into a single 64-bit
//! integer register value and only distinguishes float width. On 64-bit
//! targets that matches the C ABI for all supported types, so the number of
//! monomorphized call sites stays small (3 argument classes ^ arity, times 4
//! return classes).

use std::ffi::{CStr, CString, c_char, c_void};

use mlua::prelude::*;

use crate::signature::{ArgClass, ArgType, RetClass, RetType, Signature};

/// A converted argument, ready to be placed in a register or stack slot.
#[derive(Clone, Copy, Debug)]
enum RawArg {
    Int(u64),
    F32(f32),
    F64(f64),
}

impl RawArg {
    fn class(self) -> ArgClass {
        match self {
            Self::Int(_) => ArgClass::Int,
            Self::F32(_) => ArgClass::F32,
            Self::F64(_) => ArgClass::F64,
        }
    }

    fn as_u64(self) -> u64 {
        match self {
            Self::Int(value) => value,
            other => unreachable!("integer call site received {other:?}"),
        }
    }

    fn as_f32(self) -> f32 {
        match self {
            Self::F32(value) => value,
            other => unreachable!("float call site received {other:?}"),
        }
    }

    fn as_f64(self) -> f64 {
        match self {
            Self::F64(value) => value,
            other => unreachable!("double call site received {other:?}"),
        }
    }
}

/// Arguments converted for one call, plus the C string buffers that back
/// `p` arguments. The buffers must outlive the native call.
struct PreparedArgs {
    values: Vec<RawArg>,
    pinned: Vec<CString>,
}

// Exact-arity typed calls. Every argument class maps onto one of u64, f32 or
// f64, and every return class onto (), u64, f32 or f64, so these few functions
// cover the whole supported signature space.

unsafe fn call_0<R>(address: usize) -> R {
    let function: unsafe extern "C" fn() -> R = unsafe { std::mem::transmute::<usize, _>(address) };
    unsafe { function() }
}

unsafe fn call_1<A0, R>(address: usize, a0: A0) -> R {
    let function: unsafe extern "C" fn(A0) -> R =
        unsafe { std::mem::transmute::<usize, _>(address) };
    unsafe { function(a0) }
}

unsafe fn call_2<A0, A1, R>(address: usize, a0: A0, a1: A1) -> R {
    let function: unsafe extern "C" fn(A0, A1) -> R =
        unsafe { std::mem::transmute::<usize, _>(address) };
    unsafe { function(a0, a1) }
}

unsafe fn call_3<A0, A1, A2, R>(address: usize, a0: A0, a1: A1, a2: A2) -> R {
    let function: unsafe extern "C" fn(A0, A1, A2) -> R =
        unsafe { std::mem::transmute::<usize, _>(address) };
    unsafe { function(a0, a1, a2) }
}

unsafe fn call_4<A0, A1, A2, A3, R>(address: usize, a0: A0, a1: A1, a2: A2, a3: A3) -> R {
    let function: unsafe extern "C" fn(A0, A1, A2, A3) -> R =
        unsafe { std::mem::transmute::<usize, _>(address) };
    unsafe { function(a0, a1, a2, a3) }
}

/// Turns a list of argument markers into a fully typed call.
macro_rules! call_spread {
    ($address:expr, $ret:ty; []; []) => {
        call_0::<$ret>($address)
    };
    ($address:expr, $ret:ty; [$a0:ty]; [$v0:expr]) => {
        call_1::<$a0, $ret>($address, $v0)
    };
    ($address:expr, $ret:ty; [$a0:ty, $a1:ty]; [$v0:expr, $v1:expr]) => {
        call_2::<$a0, $a1, $ret>($address, $v0, $v1)
    };
    ($address:expr, $ret:ty; [$a0:ty, $a1:ty, $a2:ty]; [$v0:expr, $v1:expr, $v2:expr]) => {
        call_3::<$a0, $a1, $a2, $ret>($address, $v0, $v1, $v2)
    };
    ($address:expr, $ret:ty; [$a0:ty, $a1:ty, $a2:ty, $a3:ty]; [$v0:expr, $v1:expr, $v2:expr, $v3:expr]) => {
        call_4::<$a0, $a1, $a2, $a3, $ret>($address, $v0, $v1, $v2, $v3)
    };
}

/// Dispatches one argument at a time, accumulating the concrete register types
/// until the marker list is empty.
macro_rules! dispatch_call {
    ($address:expr, $ret:ty, $values:expr, $index:expr; [$($arg_ty:ty),*]; [$($arg_value:expr),*]; []) => {
        call_spread!($address, $ret; [$($arg_ty),*]; [$($arg_value),*])
    };
    ($address:expr, $ret:ty, $values:expr, $index:expr; [$($arg_ty:ty),*]; [$($arg_value:expr),*]; [_ $(, $rest:tt)*]) => {
        match $values[$index].class() {
            ArgClass::Int => dispatch_call!(
                $address, $ret, $values, $index + 1;
                [$($arg_ty,)* u64];
                [$($arg_value,)* $values[$index].as_u64()];
                [$($rest),*]
            ),
            ArgClass::F32 => dispatch_call!(
                $address, $ret, $values, $index + 1;
                [$($arg_ty,)* f32];
                [$($arg_value,)* $values[$index].as_f32()];
                [$($rest),*]
            ),
            ArgClass::F64 => dispatch_call!(
                $address, $ret, $values, $index + 1;
                [$($arg_ty,)* f64];
                [$($arg_value,)* $values[$index].as_f64()];
                [$($rest),*]
            ),
        }
    };
}

/// Expands the arity match for the bounded argument count.
macro_rules! dispatch_by_arity {
    ($address:expr, $ret:ty, $values:expr) => {
        match $values.len() {
            0 => dispatch_call!($address, $ret, $values, 0; []; []; []),
            1 => dispatch_call!($address, $ret, $values, 0; []; []; [_]),
            2 => dispatch_call!($address, $ret, $values, 0; []; []; [_, _]),
            3 => dispatch_call!($address, $ret, $values, 0; []; []; [_, _, _]),
            4 => dispatch_call!($address, $ret, $values, 0; []; []; [_, _, _, _]),
            _ => unreachable!("argument count is validated before dispatch"),
        }
    };
}

/// Calls the native function at `address` with the given Lua arguments.
///
/// # Safety
///
/// The address and signature must describe a real function with a compatible
/// C ABI, and bad values can crash the process. The caller's Lua state must be
/// running on one thread for the whole call; the invoker never yields.
pub(crate) fn invoke(
    lua: &Lua,
    address: usize,
    signature: &Signature,
    args: LuaMultiValue,
) -> LuaResult<LuaMultiValue> {
    if !cfg!(target_pointer_width = "64") {
        return Err(LuaError::RuntimeError(
            "ffi calls are only supported on 64-bit targets".to_string(),
        ));
    }

    let args = args.into_vec();
    let PreparedArgs { values, pinned } = prepare_args(signature, &args)?;

    let result = match signature.ret.class() {
        RetClass::Void => {
            unsafe { dispatch_by_arity!(address, (), values) };
            Ok(LuaMultiValue::new())
        }
        RetClass::Int => {
            let raw: u64 = unsafe { dispatch_by_arity!(address, u64, values) };
            int_return_to_lua(lua, signature.ret, raw)
        }
        RetClass::F32 => {
            let raw: f32 = unsafe { dispatch_by_arity!(address, f32, values) };
            Ok(single(LuaValue::Number(f64::from(raw))))
        }
        RetClass::F64 => {
            let raw: f64 = unsafe { dispatch_by_arity!(address, f64, values) };
            Ok(single(LuaValue::Number(raw)))
        }
    };

    // The native call is done, so the C string buffers can be released now.
    drop(pinned);
    result
}

fn single(value: LuaValue) -> LuaMultiValue {
    LuaMultiValue::from_vec(vec![value])
}

fn int_return_to_lua(lua: &Lua, ret: RetType, raw: u64) -> LuaResult<LuaMultiValue> {
    let value = match ret {
        RetType::I32 => LuaValue::Integer(i64::from(raw as u32 as i32)),
        RetType::U32 => LuaValue::Integer(i64::from(raw as u32)),
        RetType::I64 => LuaValue::Integer(raw as i64),
        // Luau integers are signed 64-bit; values that do not fit become a
        // float so the magnitude is not silently mangled.
        RetType::U64 => {
            if raw <= i64::MAX as u64 {
                LuaValue::Integer(raw as i64)
            } else {
                LuaValue::Number(raw as f64)
            }
        }
        RetType::Ptr => LuaValue::LightUserData(LuaLightUserData(raw as usize as *mut c_void)),
        // A NULL pointer has no string to read, so it becomes nil.
        RetType::CStr => {
            let pointer = raw as usize as *const c_char;
            if pointer.is_null() {
                LuaValue::Nil
            } else {
                // Reading the string is the caller's responsibility: a bad
                // pointer or a missing NUL terminator can crash the process.
                let bytes = unsafe { CStr::from_ptr(pointer) }.to_bytes();
                LuaValue::String(lua.create_string(bytes)?)
            }
        }
        other => unreachable!("{other:?} is not an integer-class return"),
    };
    Ok(single(value))
}

fn prepare_args(signature: &Signature, args: &[LuaValue]) -> LuaResult<PreparedArgs> {
    if args.len() != signature.args.len() {
        return Err(LuaError::RuntimeError(format!(
            "expected {} argument(s) for signature '{signature}', got {}",
            signature.args.len(),
            args.len()
        )));
    }

    let mut values = Vec::with_capacity(args.len());
    let mut pinned = Vec::new();
    for (index, (ty, value)) in signature.args.iter().zip(args).enumerate() {
        values.push(convert_arg(index, *ty, value, &mut pinned)?);
    }
    Ok(PreparedArgs { values, pinned })
}

fn convert_arg(
    index: usize,
    ty: ArgType,
    value: &LuaValue,
    pinned: &mut Vec<CString>,
) -> LuaResult<RawArg> {
    let position = index + 1;
    match ty {
        ArgType::I32 => {
            let value = lua_integer(value)
                .ok_or_else(|| type_error(position, "an integer for i (int32)", value))?;
            let clamped = i32::try_from(value)
                .map_err(|_| range_error(position, "i (int32: -2147483648..2147483647)", value))?;
            Ok(RawArg::Int(u64::from(clamped as u32)))
        }
        ArgType::U32 => {
            let value = lua_integer(value)
                .ok_or_else(|| type_error(position, "an integer for I (uint32)", value))?;
            let clamped = u32::try_from(value)
                .map_err(|_| range_error(position, "I (uint32: 0..4294967295)", value))?;
            Ok(RawArg::Int(u64::from(clamped)))
        }
        ArgType::I64 => {
            let value = lua_integer(value)
                .ok_or_else(|| type_error(position, "an integer for l (int64)", value))?;
            Ok(RawArg::Int(value as u64))
        }
        ArgType::U64 => {
            let value = lua_integer(value)
                .ok_or_else(|| type_error(position, "an integer for L (uint64)", value))?;
            let clamped = u64::try_from(value)
                .map_err(|_| range_error(position, "L (uint64: 0..9223372036854775807)", value))?;
            Ok(RawArg::Int(clamped))
        }
        ArgType::F32 => {
            let value = lua_number(value)
                .ok_or_else(|| type_error(position, "a number for f (float32)", value))?;
            Ok(RawArg::F32(value as f32))
        }
        ArgType::F64 => {
            let value = lua_number(value)
                .ok_or_else(|| type_error(position, "a number for d (float64)", value))?;
            Ok(RawArg::F64(value))
        }
        ArgType::Ptr => match value {
            LuaValue::Nil => Ok(RawArg::Int(0)),
            LuaValue::LightUserData(pointer) => Ok(RawArg::Int(pointer.0 as usize as u64)),
            LuaValue::String(string) => Ok(RawArg::Int(pin_c_string(position, string, pinned)?)),
            other => Err(type_error(
                position,
                "a pointer for p (light userdata, string or nil)",
                other,
            )),
        },
        ArgType::CStr => match value {
            LuaValue::Nil => Ok(RawArg::Int(0)),
            LuaValue::String(string) => Ok(RawArg::Int(pin_c_string(position, string, pinned)?)),
            other => Err(type_error(position, "a string for s (C string)", other)),
        },
    }
}

/// Copies a Lua string into a NUL terminated buffer and keeps it alive in
/// `pinned` for the duration of the call.
fn pin_c_string(position: usize, string: &LuaString, pinned: &mut Vec<CString>) -> LuaResult<u64> {
    let bytes = string.as_bytes();
    let c_string = CString::new(&*bytes).map_err(|_| {
        LuaError::RuntimeError(format!(
            "argument #{position}: string contains an interior NUL byte and cannot be passed as a C string"
        ))
    })?;
    let pointer = c_string.as_ptr() as usize;
    pinned.push(c_string);
    Ok(pointer as u64)
}

fn lua_integer(value: &LuaValue) -> Option<i64> {
    match value {
        LuaValue::Integer(value) => Some(*value),
        LuaValue::Number(number) => {
            let integral = number.is_finite() && number.fract() == 0.0;
            let in_range = (i64::MIN as f64..9_223_372_036_854_775_808.0).contains(number);
            if integral && in_range {
                Some(*number as i64)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn lua_number(value: &LuaValue) -> Option<f64> {
    match value {
        LuaValue::Integer(value) => Some(*value as f64),
        LuaValue::Number(number) => Some(*number),
        _ => None,
    }
}

fn type_error(position: usize, expected: &str, got: &LuaValue) -> LuaError {
    LuaError::RuntimeError(format!(
        "argument #{position}: expected {expected}, got {}",
        got.type_name()
    ))
}

fn range_error(position: usize, expected: &str, value: i64) -> LuaError {
    LuaError::RuntimeError(format!(
        "argument #{position}: {value} is out of range for {expected}"
    ))
}
