use core::fmt;

use glam::Vec3;
use mlua::prelude::*;
use rand::{RngExt, SeedableRng, rngs::SmallRng};

use sol_utils::TableBuilder;

use crate::exports::LuaExportsTable;

use super::Vector3;

/// Largest seed the engine accepts; anything outside `[-MAX, MAX]` (or NaN)
/// is clamped to zero instead.
const SEED_LIMIT: f64 = 9_007_199_254_740_991.0; // 2^53 - 1

/// 2^53, the denominator used to draw a uniform double on the closed [0, 1].
const UNIT_STEPS: f64 = 9_007_199_254_740_992.0;

/**
    An implementation of the [Random](https://create.roblox.com/docs/reference/engine/datatypes/Random) Roblox datatype.

    Follows the engine's documented behaviour: seeds are truncated toward zero
    and clamped to zero when outside `[-9007199254740991, 9007199254740991]`,
    `NextInteger` / `NextNumber` ranges are inclusive of both endpoints, and
    `Shuffle` is a Fisher-Yates shuffle driven by `NextInteger`.

    The underlying generator is `SmallRng` (whose state is `Clone`, which
    `Clone()` needs), so a seed always produces the same sequence within Sol,
    but the sequence itself is not guaranteed to match the engine's internal
    generator (which the documentation does not specify).
*/
#[derive(Debug, Clone)]
pub struct Random {
    rng: SmallRng,
}

impl Random {
    fn from_seed(seed: i64) -> Self {
        Self {
            rng: SmallRng::seed_from_u64(seed as u64),
        }
    }

    fn from_entropy() -> Self {
        // `rand::random` draws from the thread-local OS-seeded generator;
        // seeding the instance generator with it keeps the state cloneable.
        Self {
            rng: SmallRng::seed_from_u64(rand::random::<u64>()),
        }
    }

    /// Uniform double on the closed interval `[0, 1]`.
    fn unit_double(&mut self) -> f64 {
        let steps = self.rng.random_range(0u64..=UNIT_STEPS as u64);
        steps as f64 / UNIT_STEPS
    }

    /// Uniform integer on the closed interval `[min, max]`, with `min <= max`.
    fn integer_in(&mut self, min: i64, max: i64) -> i64 {
        let span = (i128::from(max) - i128::from(min)) as u128 + 1;
        let offset: u128 = if span > u128::from(u64::MAX) {
            // The whole i64 range: one full random 64-bit pattern.
            u128::from(self.rng.random::<u64>())
        } else {
            u128::from(self.rng.random_range(0..span as u64))
        };
        (i128::from(min) + offset as i128) as i64
    }

    fn next_number(&mut self, min: f64, max: f64) -> f64 {
        let t = self.unit_double();
        if t >= 1.0 {
            max
        } else if t <= 0.0 {
            min
        } else {
            min + (max - min) * t
        }
    }
}

fn truncate_i64(value: f64) -> i64 {
    // `as` on f64 saturates and maps NaN to zero, which is exactly the
    // truncation-toward-zero behaviour wanted here.
    value.trunc() as i64
}

impl LuaExportsTable for Random {
    const EXPORT_NAME: &'static str = "Random";

    fn create_exports_table(lua: Lua) -> LuaResult<LuaTable> {
        let random_new = |_: &Lua, args: LuaMultiValue| {
            // The engine only accepts a number as the seed: numeric strings
            // are not coerced, every other type is a typed argument error.
            // No argument and an explicit nil both draw from entropy
            // (https://create.roblox.com/docs/reference/engine/datatypes/Random#new).
            let seed = match args.into_iter().next().unwrap_or(LuaValue::Nil) {
                LuaValue::Nil => None,
                LuaValue::Number(number) => Some(number),
                LuaValue::Integer(integer) => Some(integer as f64),
                other => {
                    return Err(LuaError::RuntimeError(format!(
                        "invalid argument #1 to 'new' (number expected, got {})",
                        other.type_name()
                    )));
                }
            };
            Ok(match seed {
                None => Random::from_entropy(),
                Some(seed) => {
                    let truncated = seed.trunc();
                    let seed = if truncated.is_nan()
                        || !(-SEED_LIMIT..=SEED_LIMIT).contains(&truncated)
                    {
                        0
                    } else {
                        truncated as i64
                    };
                    Random::from_seed(seed)
                }
            })
        };

        TableBuilder::new(lua)?
            .with_function("new", random_new)?
            .build_readonly()
    }
}

impl LuaUserData for Random {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("NextInteger", |_, this, (min, max): (f64, f64)| {
            let (min, max) = (truncate_i64(min), truncate_i64(max));
            // Documented: out-of-order bounds are swapped, not rejected.
            let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
            Ok(this.integer_in(lo, hi))
        });

        methods.add_method_mut("NextNumber", |_, this, args: LuaMultiValue| {
            let mut values = args.into_iter();
            let first = values.next().unwrap_or(LuaValue::Nil);
            let second = values.next().unwrap_or(LuaValue::Nil);
            match (&first, &second) {
                (LuaValue::Nil, LuaValue::Nil) => Ok(this.next_number(0.0, 1.0)),
                (a, b) => {
                    let min = number_argument("NextNumber", 1, a)?;
                    let max = number_argument("NextNumber", 2, b)?;
                    Ok(this.next_number(min, max))
                }
            }
        });

        methods.add_method_mut("NextUnitVector", |_, this, ()| {
            // Uniform on the sphere: z uniform on [-1, 1], azimuth uniform on
            // [0, 2pi), radius sqrt(1 - z^2).
            let z = this.unit_double().mul_add(2.0, -1.0);
            let azimuth = this.unit_double() * core::f64::consts::TAU;
            let radius = (1.0 - z * z).max(0.0).sqrt();
            Ok(Vector3(Vec3::new(
                (radius * azimuth.cos()) as f32,
                (radius * azimuth.sin()) as f32,
                z as f32,
            )))
        });

        methods.add_method_mut("Shuffle", |_, this, value: LuaValue| {
            let LuaValue::Table(table) = value else {
                return Err(LuaError::RuntimeError(format!(
                    "invalid argument #1 to 'Shuffle' (table expected, got {})",
                    value.type_name()
                )));
            };
            shuffle_table(this, &table)
        });

        methods.add_method("Clone", |_, this, ()| Ok(this.clone()));
    }
}

fn number_argument(method: &str, position: usize, value: &LuaValue) -> LuaResult<f64> {
    match value {
        LuaValue::Number(number) => Ok(*number),
        LuaValue::Integer(integer) => Ok(*integer as f64),
        other => Err(LuaError::RuntimeError(format!(
            "invalid argument #{position} to '{method}' (number expected, got {})",
            other.type_name()
        ))),
    }
}

/// Fisher-Yates shuffle over the array part of `table`, raw (no metamethods),
/// using `n - 1` calls to `NextInteger`.
fn shuffle_table(random: &mut Random, table: &LuaTable) -> LuaResult<()> {
    let len = table.raw_len();
    // Read the array part up front: any nil in `1..=len` is a hole, and
    // shuffling would make the table's length ambiguous.
    let mut items = Vec::with_capacity(len);
    for index in 1..=len {
        let value: LuaValue = table.raw_get(index)?;
        if value.is_nil() {
            return Err(LuaError::RuntimeError(
                "Unable to shuffle table with nil holes".to_string(),
            ));
        }
        items.push(value);
    }
    for i in (1..len).rev() {
        // j = NextInteger(1, i + 1) in one-based Lua indexing.
        let j = random.integer_in(1, (i + 1) as i64) as usize;
        items.swap(i, j - 1);
    }
    for (offset, value) in items.into_iter().enumerate() {
        table.raw_set(offset + 1, value)?;
    }
    Ok(())
}

impl fmt::Display for Random {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The engine's exact tostring format for Random is undocumented; a
        // stable descriptive name keeps it printable and distinct from tables.
        write!(f, "Random")
    }
}
