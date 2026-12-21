use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicI64, Ordering},
    },
};

use mlua::prelude::*;

use crate::lock;

/// Process-wide registry backing `thread.shared_atomic`.
static SHARED_ATOMICS: OnceLock<Mutex<HashMap<String, Arc<AtomicI64>>>> = OnceLock::new();

fn shared_registry() -> &'static Mutex<HashMap<String, Arc<AtomicI64>>> {
    SHARED_ATOMICS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns the process-wide atomic registered under `name`, creating it with
/// `initial` (or zero) on first use.
pub(crate) fn shared_atomic(name: &str, initial: Option<i64>) -> Arc<AtomicI64> {
    let mut registry = lock(shared_registry());
    Arc::clone(
        registry
            .entry(name.to_owned())
            .or_insert_with(|| Arc::new(AtomicI64::new(initial.unwrap_or(0)))),
    )
}

/// Converts one Lua value into the `i64` range an atomic stores.
///
/// # Errors
///
/// Errors for non-numeric values, fractional numbers and values outside the
/// signed 64-bit range.
pub(crate) fn value_to_i64(value: LuaValue, what: &str) -> Result<i64, String> {
    match value {
        LuaValue::Integer(integer) => Ok(integer),
        LuaValue::Number(number) => number_to_i64(number, what),
        other => Err(format!(
            "{what} expects an integer, got {}",
            other.type_name()
        )),
    }
}

fn number_to_i64(number: f64, what: &str) -> Result<i64, String> {
    if !number.is_finite() || number.fract() != 0.0 {
        return Err(format!("{what} expects an integer, got {number}"));
    }
    // 2^63 is exactly representable as f64 but outside i64, hence the open
    // upper bound.
    if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&number) {
        return Err(format!(
            "{what} integer {number} is outside the 64-bit range"
        ));
    }
    Ok(number as i64)
}

/// The `Atomic` userdata: a shared signed 64-bit counter.
///
/// The same `Arc<AtomicI64>` can be wrapped by several Lua VMs at once, which
/// is what makes `thread.shared_atomic` usable from inside worker sources.
#[derive(Clone)]
pub(crate) struct Atomic {
    inner: Arc<AtomicI64>,
}

impl Atomic {
    pub(crate) fn new(value: i64) -> Self {
        Self {
            inner: Arc::new(AtomicI64::new(value)),
        }
    }

    pub(crate) fn from_shared(inner: Arc<AtomicI64>) -> Self {
        Self { inner }
    }
}

impl LuaUserData for Atomic {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("add", |_, this, value: LuaValue| {
            let delta = value_to_i64(value, "add").map_err(LuaError::runtime)?;
            let previous = this.inner.fetch_add(delta, Ordering::SeqCst);
            Ok(previous.wrapping_add(delta) as f64)
        });
        methods.add_method("sub", |_, this, value: LuaValue| {
            let delta = value_to_i64(value, "sub").map_err(LuaError::runtime)?;
            let previous = this.inner.fetch_sub(delta, Ordering::SeqCst);
            Ok(previous.wrapping_sub(delta) as f64)
        });
        methods.add_method("load", |_, this, ()| {
            Ok(this.inner.load(Ordering::SeqCst) as f64)
        });
        methods.add_method("store", |_, this, value: LuaValue| {
            let value = value_to_i64(value, "store").map_err(LuaError::runtime)?;
            this.inner.store(value, Ordering::SeqCst);
            Ok(())
        });
        methods.add_method("cas", |_, this, (expected, new): (LuaValue, LuaValue)| {
            let expected = value_to_i64(expected, "cas").map_err(LuaError::runtime)?;
            let new = value_to_i64(new, "cas").map_err(LuaError::runtime)?;
            Ok(this
                .inner
                .compare_exchange(expected, new, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok())
        });
        methods.add_method("exchange", |_, this, value: LuaValue| {
            let value = value_to_i64(value, "exchange").map_err(LuaError::runtime)?;
            Ok(this.inner.swap(value, Ordering::SeqCst) as f64)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(prefix: &str) -> String {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        format!(
            "{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }

    #[test]
    fn operations_through_lua() {
        let lua = Lua::new();
        let atomic = lua.create_userdata(Atomic::new(10)).unwrap();
        lua.globals().set("a", atomic).unwrap();
        let (before, swapped, old, after): (f64, bool, f64, f64) = lua
            .load(
                r"
                a:add(5)
                a:sub(3)
                local before = a:load()
                local swapped = a:cas(12, 20)
                local old = a:exchange(2)
                return before, swapped, old, a:load()
                ",
            )
            .eval()
            .unwrap();
        assert_eq!(before, 12.0);
        assert!(swapped);
        assert_eq!(old, 20.0);
        assert_eq!(after, 2.0);
    }

    #[test]
    fn store_and_failed_cas() {
        let lua = Lua::new();
        let atomic = lua.create_userdata(Atomic::new(1)).unwrap();
        lua.globals().set("a", atomic).unwrap();
        let (stored, swapped): (f64, bool) = lua
            .load(
                r"
                a:store(7)
                local swapped = a:cas(1, 2)
                return a:load(), swapped
                ",
            )
            .eval()
            .unwrap();
        assert_eq!(stored, 7.0);
        assert!(!swapped);
    }

    #[test]
    fn rejects_fractional_and_non_numeric_values() {
        let lua = Lua::new();
        let atomic = lua.create_userdata(Atomic::new(0)).unwrap();
        lua.globals().set("a", atomic).unwrap();
        assert!(lua.load("a:add(1.5)").exec().is_err());
        assert!(lua.load("a:store('nope')").exec().is_err());
    }

    #[test]
    fn shared_registry_returns_the_same_atomic() {
        let name = unique("shared-atomic");
        let first = shared_atomic(&name, Some(5));
        let second = shared_atomic(&name, Some(100));
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(second.load(Ordering::SeqCst), 5);
        first.fetch_add(2, Ordering::SeqCst);
        assert_eq!(shared_atomic(&name, None).load(Ordering::SeqCst), 7);
    }

    #[test]
    fn cas_race_loses_no_updates() {
        let shared = Arc::new(AtomicI64::new(0));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    for _ in 0..1250 {
                        loop {
                            let value = shared.load(Ordering::SeqCst);
                            if shared
                                .compare_exchange(
                                    value,
                                    value + 1,
                                    Ordering::SeqCst,
                                    Ordering::SeqCst,
                                )
                                .is_ok()
                            {
                                break;
                            }
                        }
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(shared.load(Ordering::SeqCst), 10_000);
    }
}
