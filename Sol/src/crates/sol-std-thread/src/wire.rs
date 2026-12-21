use mlua::prelude::*;

/// Maximum table nesting accepted when passing values between VMs.
pub(crate) const JOB_MAX_DEPTH: usize = 64;
/// Channel messages are meant to be small, so they get a shallower limit.
pub(crate) const CHANNEL_MAX_DEPTH: usize = 8;

/// A Lua value that can cross a VM boundary.
///
/// Values are copied by value: shared references between tables and table
/// identity are not preserved, and cyclic tables are rejected.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WireValue {
    Nil,
    Boolean(bool),
    Integer(i64),
    Number(f64),
    String(Vec<u8>),
    Table(Vec<(WireValue, WireValue)>),
}

/// Converts a Lua value into a [`WireValue`].
///
/// # Errors
///
/// Errors for values that cannot cross a VM boundary (functions, threads,
/// userdata, ...), for cyclic tables and for tables nested deeper than
/// `max_depth`.
pub(crate) fn to_wire(value: LuaValue, max_depth: usize) -> Result<WireValue, String> {
    convert(value, 0, max_depth, &mut Vec::new())
}

/// `path` holds the tables currently being converted, by identity, so a cycle
/// is rejected instead of being expanded until the depth limit fires: a cycle
/// with a branching factor of two would produce 2^64 nodes first. Shared
/// references that are not cycles are still duplicated, as documented.
fn convert(
    value: LuaValue,
    depth: usize,
    max_depth: usize,
    path: &mut Vec<*const std::ffi::c_void>,
) -> Result<WireValue, String> {
    match value {
        LuaValue::Nil => Ok(WireValue::Nil),
        LuaValue::Boolean(boolean) => Ok(WireValue::Boolean(boolean)),
        LuaValue::Integer(integer) => Ok(WireValue::Integer(integer)),
        LuaValue::Number(number) => Ok(WireValue::Number(number)),
        LuaValue::String(string) => Ok(WireValue::String(string.as_bytes().to_vec())),
        LuaValue::Table(table) => {
            if depth >= max_depth {
                return Err(format!("table is nested more than {max_depth} levels deep"));
            }
            let pointer = table.to_pointer();
            if path.contains(&pointer) {
                return Err("cannot pass a cyclic table between VMs".to_owned());
            }
            path.push(pointer);
            let outcome = convert_pairs(table, depth, max_depth, path);
            path.pop();
            outcome
        }
        other => Err(format!(
            "cannot pass {} between VMs \
             (only nil, booleans, numbers, strings and tables are supported)",
            other.type_name()
        )),
    }
}

fn convert_pairs(
    table: LuaTable,
    depth: usize,
    max_depth: usize,
    path: &mut Vec<*const std::ffi::c_void>,
) -> Result<WireValue, String> {
    // `raw_len` is the array border: exact for array-shaped tables (the
    // common job payload) and a cheap lower bound otherwise.
    let mut pairs = Vec::with_capacity(table.raw_len());
    for pair in table.pairs::<LuaValue, LuaValue>() {
        let (key, value) = pair.map_err(|err| format!("failed to read table: {err}"))?;
        pairs.push((
            convert(key, depth + 1, max_depth, path)?,
            convert(value, depth + 1, max_depth, path)?,
        ));
    }
    Ok(WireValue::Table(pairs))
}

/// Recreates a [`WireValue`] inside a Lua VM.
///
/// # Errors
///
/// Errors when out of memory.
pub(crate) fn from_wire(lua: &Lua, value: &WireValue) -> LuaResult<LuaValue> {
    match value {
        WireValue::Nil => Ok(LuaValue::Nil),
        WireValue::Boolean(boolean) => Ok(LuaValue::Boolean(*boolean)),
        WireValue::Integer(integer) => Ok(LuaValue::Integer(*integer)),
        WireValue::Number(number) => Ok(LuaValue::Number(*number)),
        WireValue::String(bytes) => Ok(LuaValue::String(lua.create_string(bytes)?)),
        WireValue::Table(pairs) => {
            // Integer keys are what Luau puts in the array part; without the
            // hint it rehashes (and reallocates) on every doubling.
            let array_hint = pairs
                .iter()
                .filter(|(key, _)| matches!(key, WireValue::Integer(index) if *index >= 1))
                .count();
            let table = lua.create_table_with_capacity(array_hint, pairs.len() - array_hint)?;
            for (key, value) in pairs {
                let key = from_wire(lua, key)?;
                let value = from_wire(lua, value)?;
                // A nil key or value cannot be stored in a Lua table; the
                // source table could never contain one anyway.
                if key != LuaValue::Nil && value != LuaValue::Nil {
                    table.raw_set(key, value)?;
                }
            }
            Ok(LuaValue::Table(table))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_primitives_and_tables() {
        let lua = Lua::new();
        let original: LuaValue = lua
            .load(
                r#"
                return {
                    1, 2.5, "three", true, false,
                    nested = { deep = { "value" } },
                    [10] = "ten",
                }
            "#,
            )
            .eval()
            .unwrap();
        let wire = to_wire(original.clone(), JOB_MAX_DEPTH).unwrap();
        let restored = from_wire(&lua, &wire).unwrap();

        // Compare field by field: table identity is not preserved.
        let (original, restored) = match (original, restored) {
            (LuaValue::Table(a), LuaValue::Table(b)) => (a, b),
            _ => panic!("expected two tables"),
        };
        for index in 1..=4 {
            assert_eq!(
                original.raw_get::<LuaValue>(index).unwrap(),
                restored.raw_get::<LuaValue>(index).unwrap()
            );
        }
        assert_eq!(
            original.raw_get::<LuaValue>(5).unwrap(),
            restored.raw_get::<LuaValue>(5).unwrap()
        );
        assert_eq!(
            original
                .get::<LuaTable>("nested")
                .unwrap()
                .get::<LuaTable>("deep")
                .unwrap()
                .get::<String>(1)
                .unwrap(),
            restored
                .get::<LuaTable>("nested")
                .unwrap()
                .get::<LuaTable>("deep")
                .unwrap()
                .get::<String>(1)
                .unwrap()
        );
        assert_eq!(
            original.get::<String>(10).unwrap(),
            restored.get::<String>(10).unwrap()
        );
    }

    #[test]
    fn rejects_functions() {
        let lua = Lua::new();
        let function: LuaValue = lua.load("return function() end").eval().unwrap();
        let message = to_wire(function, JOB_MAX_DEPTH).unwrap_err();
        assert!(
            message.contains("function"),
            "unexpected message: {message}"
        );
    }

    #[test]
    fn rejects_too_deep_tables() {
        let lua = Lua::new();
        let deep: LuaValue = lua
            .load("local t = {} local root = t for _ = 1, 10 do t.child = {} t = t.child end return root")
            .eval()
            .unwrap();
        assert!(to_wire(deep.clone(), 8).is_err());
        assert!(to_wire(deep, 16).is_ok());
    }

    #[test]
    fn rejects_cycles() {
        let lua = Lua::new();
        let cyclic: LuaValue = lua.load("local t = {} t.self = t return t").eval().unwrap();
        assert!(to_wire(cyclic, 16).is_err());
    }

    #[test]
    fn rejects_branching_cycles_without_expanding_them() {
        let lua = Lua::new();
        // Depth alone would expand this to 2^64 nodes before it errors.
        let cyclic: LuaValue = lua
            .load("local t = {} t[1] = t t[2] = t return t")
            .eval()
            .unwrap();
        let message = to_wire(cyclic, JOB_MAX_DEPTH).unwrap_err();
        assert!(message.contains("cyclic"), "unexpected message: {message}");
    }

    #[test]
    fn shared_references_are_duplicated_not_rejected() {
        let lua = Lua::new();
        let value: LuaValue = lua
            .load("local shared = { 1 } return { a = shared, b = shared }")
            .eval()
            .unwrap();
        let wire = to_wire(value, JOB_MAX_DEPTH).unwrap();
        let restored = from_wire(&lua, &wire).unwrap();
        let restored = match restored {
            LuaValue::Table(table) => table,
            other => panic!("expected a table, got {}", other.type_name()),
        };
        let a: LuaTable = restored.get("a").unwrap();
        let b: LuaTable = restored.get("b").unwrap();
        assert_eq!(a.raw_get::<f64>(1).unwrap(), 1.0);
        assert_eq!(b.raw_get::<f64>(1).unwrap(), 1.0);
        // Copies, not aliases: the source had one table, the copy has two.
        assert_ne!(a.to_pointer(), b.to_pointer());
    }

    #[test]
    fn depth_limit_is_exact() {
        let lua = Lua::new();
        let chain = |tables: usize| -> LuaValue {
            lua.load(format!(
                "local t = {{}} local root = t \
                 for _ = 2, {tables} do t.child = {{}} t = t.child end return root"
            ))
            .eval()
            .unwrap()
        };
        assert!(to_wire(chain(8), 8).is_ok());
        assert!(to_wire(chain(9), 8).is_err());
    }

    #[test]
    fn round_trips_binary_strings_and_special_numbers() {
        let lua = Lua::new();
        let value: LuaValue = lua
            .load(
                r#"
                return {
                    binary = string.char(0, 255, 128) .. "abc",
                    big = string.rep("x", 1024 * 1024),
                    nan = 0 / 0,
                    inf = math.huge,
                    neg_inf = -math.huge,
                    integer = 7,
                    fraction = 7.5,
                }
                "#,
            )
            .eval()
            .unwrap();
        let wire = to_wire(value, JOB_MAX_DEPTH).unwrap();
        let restored = from_wire(&lua, &wire).unwrap();
        let restored = match restored {
            LuaValue::Table(table) => table,
            other => panic!("expected a table, got {}", other.type_name()),
        };

        let binary: LuaString = restored.get("binary").unwrap();
        assert_eq!(
            binary.as_bytes().to_vec(),
            vec![0, 255, 128, b'a', b'b', b'c']
        );
        let big: LuaString = restored.get("big").unwrap();
        assert_eq!(big.as_bytes().len(), 1024 * 1024);

        let nan: f64 = restored.get("nan").unwrap();
        assert!(nan.is_nan());
        assert_eq!(restored.get::<f64>("inf").unwrap(), f64::INFINITY);
        assert_eq!(restored.get::<f64>("neg_inf").unwrap(), f64::NEG_INFINITY);
        assert_eq!(restored.get::<f64>("integer").unwrap(), 7.0);
        assert_eq!(restored.get::<f64>("fraction").unwrap(), 7.5);
    }
}
