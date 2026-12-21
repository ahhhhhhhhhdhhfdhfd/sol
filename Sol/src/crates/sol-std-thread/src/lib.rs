#![allow(clippy::cargo_common_metadata)]

mod atomic;
mod channel;
mod pool;
mod wire;

use std::sync::{Mutex, MutexGuard, PoisonError};

use mlua::prelude::*;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/// Locks a mutex, recovering the data if a previous holder panicked.
///
/// Every lock in this crate guards plain data that stays valid after a panic,
/// so poisoning is not a reason to fail a job.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Returns a string containing type definitions for the `thread` library.
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/// Creates the `thread` standard library module.
///
/// # Errors
///
/// Errors when out of memory.
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    build_module(lua, true)
}

/// Creates the reduced `thread` table exposed inside worker VMs.
///
/// Workers get atomics and channels (the cross-VM primitives) but not
/// `pool`/`parallel`, so a job cannot recursively spawn unbounded threads.
pub(crate) fn worker_module(lua: Lua) -> LuaResult<LuaTable> {
    build_module(lua, false)
}

fn build_module(lua: Lua, with_pool: bool) -> LuaResult<LuaTable> {
    let t = lua.create_table()?;
    t.set("version", "sol-thread")?;

    if with_pool {
        t.set(
            "pool",
            lua.create_function(|lua, size: Option<f64>| {
                let pool = pool::create_pool(size).map_err(LuaError::runtime)?;
                lua.create_userdata(pool)
            })?,
        )?;

        t.set(
            "parallel",
            lua.create_function(|lua, (source, count): (LuaValue, Option<f64>)| {
                pool::parallel(lua, source, count)
            })?,
        )?;
    }

    t.set(
        "atomic",
        lua.create_function(|lua, value: Option<LuaValue>| {
            let initial = match value {
                Some(value) => atomic::value_to_i64(value, "atomic").map_err(LuaError::runtime)?,
                None => 0,
            };
            lua.create_userdata(atomic::Atomic::new(initial))
        })?,
    )?;

    t.set(
        "shared_atomic",
        lua.create_function(|lua, (name, initial): (String, Option<LuaValue>)| {
            let initial = match initial {
                Some(value) => {
                    Some(atomic::value_to_i64(value, "shared_atomic").map_err(LuaError::runtime)?)
                }
                None => None,
            };
            let shared = atomic::shared_atomic(&name, initial);
            lua.create_userdata(atomic::Atomic::from_shared(shared))
        })?,
    )?;

    t.set(
        "channel",
        lua.create_function(|lua, name: Option<String>| {
            let channel = match name {
                Some(name) => channel::Channel::shared(&name),
                None => channel::Channel::new(),
            };
            lua.create_userdata(channel)
        })?,
    )?;

    t.set_readonly(true);
    Ok(t)
}
