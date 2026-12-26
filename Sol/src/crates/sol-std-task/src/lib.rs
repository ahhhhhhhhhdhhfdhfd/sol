#![allow(clippy::cargo_common_metadata)]

use std::time::{Duration, Instant};

use async_io::Timer;
use futures_lite::future::yield_now;

use mlua::prelude::*;
use mlua_luau_scheduler::Functions;

use sol_utils::TableBuilder;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/**
    Returns a string containing type definitions for the `task` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Creates the `task` standard library module.

    # Errors

    Errors when out of memory, or if default Lua globals are missing.
*/
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let fns = Functions::new(lua.clone())?;

    // Create wait & delay functions
    // NOTE: Both are Lua wrappers around Rust cores so argument validation
    // can raise genuine-style Lua errors (exact strings, `level 2` prefix
    // at the caller) instead of mlua conversion errors.
    let wait_core = lua.create_async_function(wait)?;
    let task_wait_env = TableBuilder::new(lua.clone())?
        .with_value("error", lua.globals().get::<LuaFunction>("error")?)?
        .with_value("type", lua.globals().get::<LuaFunction>("type")?)?
        .with_value("wait_core", wait_core)?
        .build_readonly()?;
    let task_wait = lua
        .load(WAIT_WRAPPER_LUA)
        .set_name("task.wait")
        .set_environment(task_wait_env)
        .call::<LuaFunction>(())?;

    let task_delay_env = TableBuilder::new(lua.clone())?
        .with_value("select", lua.globals().get::<LuaFunction>("select")?)?
        .with_value("spawn", fns.spawn.clone())?
        .with_value("defer", fns.defer.clone())?
        .with_value("wait", task_wait.clone())?
        .build_readonly()?;
    let delay_impl = lua
        .load(DELAY_IMPL_LUA)
        .set_name("task.delay")
        .set_environment(task_delay_env)
        .into_function()?;

    let task_delay_wrap_env = TableBuilder::new(lua.clone())?
        .with_value("error", lua.globals().get::<LuaFunction>("error")?)?
        .with_value("select", lua.globals().get::<LuaFunction>("select")?)?
        .with_value("type", lua.globals().get::<LuaFunction>("type")?)?
        .with_value("delay_impl", delay_impl)?
        .build_readonly()?;
    let task_delay = lua
        .load(DELAY_WRAPPER_LUA)
        .set_name("task.delay")
        .set_environment(task_delay_wrap_env)
        .call::<LuaFunction>(())?;

    TableBuilder::new(lua)?
        .with_value("cancel", fns.cancel)?
        .with_value("defer", fns.defer)?
        .with_value("delay", task_delay)?
        .with_value("spawn", fns.spawn)?
        .with_value("wait", task_wait)?
        .build_readonly()
}

const DELAY_IMPL_LUA: &str = r"
return defer(function(...)
    wait(select(1, ...))
    spawn(select(2, ...))
end, ...)
";

const DELAY_WRAPPER_LUA: &str = r##"
return function(...)
    if select("#", ...) == 0 then
        error("missing argument #1 to 'delay' (number expected)", 2)
    end
    local t, f = ...
    if t ~= nil and type(t) ~= "number" then
        error("invalid argument #1 to 'delay' (number expected, got " .. type(t) .. ")", 2)
    end
    if f ~= nil and type(f) ~= "function" and type(f) ~= "thread" then
        error("invalid argument #2 to 'delay' (function expected, got " .. type(f) .. ")", 2)
    end
    return delay_impl(...)
end
"##;

const WAIT_WRAPPER_LUA: &str = r##"
return function(...)
    local secs = ...
    if secs ~= nil and type(secs) ~= "number" then
        error("invalid argument #1 to 'wait' (number expected, got " .. type(secs) .. ")", 2)
    end
    return wait_core(secs)
end
"##;

async fn wait(_: Lua, secs: Option<f64>) -> LuaResult<f64> {
    let start = Instant::now();
    // Yield even if the timer is ready by the time we poll it.
    yield_now().await;
    // Zero and omitted waits share a timer tick so loops can't busy-spin.
    let duration = Duration::try_from_secs_f64(secs.unwrap_or_default())
        .unwrap_or(Duration::ZERO)
        .max(Duration::from_millis(1));
    let _ = Timer::after(duration).await;
    Ok(start.elapsed().as_secs_f64())
}
