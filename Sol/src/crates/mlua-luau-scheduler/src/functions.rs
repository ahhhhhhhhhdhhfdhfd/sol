#![allow(clippy::too_many_lines)]

use std::{
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use mlua::prelude::*;

use crate::{
    error_callback::ThreadErrorCallback,
    queue::{DeferredThreadQueue, SpawnedThreadQueue},
    threads::{ThreadId, ThreadMap},
    traits::LuaSchedulerExt,
    util::{LuaThreadOrFunction, is_poll_pending},
};

const ERR_METADATA_NOT_ATTACHED: &str = "\
Lua state does not have scheduler metadata attached!\
\nThis is most likely caused by creating functions outside of a scheduler.\
\nScheduler functions must always be created from within an active scheduler.\
";

const EXIT_IMPL_LUA: &str = r"
exit(...)
yield()
";

const WRAP_IMPL_LUA: &str = r#"
local core_resume, create, error, select, type, unpack =
    core_resume, create, error, select, type, unpack
return function(...)
    local f = ...
    if f == nil and select('#', ...) == 0 then
        error("missing argument #1 to 'wrap' (function expected)", 0)
    end
    if type(f) ~= "function" then
        error("invalid argument #1 to 'wrap' (function expected, got " .. type(f) .. ")", 0)
    end
    local t = create(f)
    return function(...)
        -- `t` is always a thread and there is always at least one
        -- argument to resume, so the checks in the `resume` wrapper
        -- cannot fire - call the core directly.
        local r = { core_resume(t, ...) }
        if r[1] then
            return select(2, unpack(r))
        else
            error(r[2], 0)
        end
    end
end
"#;

const RESUME_IMPL_LUA: &str = r#"
local core_resume, select, type, error = core_resume, select, type, error
return function(...)
    local co = ...
    if co == nil and select('#', ...) == 0 then
        error("missing argument #1 to 'resume' (thread expected)", 0)
    end
    if type(co) ~= "thread" then
        error("invalid argument #1 to 'resume' (thread expected, got " .. type(co) .. ")", 0)
    end
    return core_resume(...)
end
"#;

const SPAWN_IMPL_LUA: &str = r#"
local core_spawn, select, type, error = core_spawn, select, type, error
return function(...)
    local f = ...
    if f == nil and select('#', ...) == 0 then
        error("missing argument #1 to 'spawn' (function expected)", 2)
    end
    local ft = type(f)
    if ft ~= "function" and ft ~= "thread" then
        error("invalid argument #1 to 'spawn' (function expected, got " .. ft .. ")", 2)
    end
    return core_spawn(...)
end
"#;

const DEFER_IMPL_LUA: &str = r#"
local core_defer, select, type, error = core_defer, select, type, error
return function(...)
    local f = ...
    if f == nil and select('#', ...) == 0 then
        error("missing argument #1 to 'defer' (function expected)", 2)
    end
    local ft = type(f)
    if ft ~= "function" and ft ~= "thread" then
        error("invalid argument #1 to 'defer' (function expected, got " .. ft .. ")", 2)
    end
    return core_defer(...)
end
"#;

const CANCEL_IMPL_LUA: &str = r#"
local core_cancel, select, type, error = core_cancel, select, type, error
return function(...)
    local t = ...
    if t == nil and select('#', ...) == 0 then
        error("missing argument #1 to 'cancel' (thread expected)", 2)
    end
    if type(t) ~= "thread" then
        error("invalid argument #1 to 'cancel' (thread expected, got " .. type(t) .. ")", 2)
    end
    return core_cancel(...)
end
"#;

/**
    The genuine Luau `coroutine.resume`, captured before it is overwritten
    by the scheduler-compatible implementation. Stored in app data so that
    repeated [`Functions::new`] calls on the same Lua state (which happen
    when several standard libraries are injected) keep using the genuine
    implementation instead of recursively capturing the override.
*/
struct GenuineResume(LuaFunction);

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

fn process_start() -> Instant {
    *PROCESS_START.get_or_init(Instant::now)
}

fn unix_secs_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or_default()
}

/**
    Installs the Roblox-style wall-clock globals `tick`, `time` and
    `elapsedTime`, which the base Luau library does not provide.

    - `tick` / `time` return fractional seconds since the Unix epoch,
      agreeing with `os.time()` and wall-clock timestamps.
    - `elapsedTime` returns monotonic seconds since this process first
      created scheduler functions.
*/
fn install_clock_globals(lua: &Lua) -> LuaResult<()> {
    let tick = lua.create_function(|_, ()| Ok(unix_secs_now()))?;
    let elapsed = lua.create_function(|_, ()| Ok(process_start().elapsed().as_secs_f64()))?;
    let globals = lua.globals();
    globals.set("tick", tick.clone())?;
    globals.set("time", tick)?;
    globals.set("elapsedTime", elapsed)?;
    Ok(())
}

fn error_value_to_string(value: &LuaValue) -> String {
    match value {
        LuaValue::String(s) => s.to_string_lossy().to_string(),
        LuaValue::Number(n) => n.to_string(),
        LuaValue::Boolean(b) => b.to_string(),
        LuaValue::Nil => "nil".to_string(),
        other => other.type_name().to_string(),
    }
}

/**
    A collection of lua functions that may be called to interact with a [`Scheduler`].

    Note that these may all be implemented using [`LuaSchedulerExt`], however, this struct
    is implemented using internal (non-public) APIs, and generally has better performance.
*/
#[derive(Clone)]
pub struct Functions {
    /**
        Implementation of `coroutine.resume` that handles async polling properly.

        Defers onto the scheduler queue if the thread calls an async function.
    */
    pub resume: LuaFunction,
    /**
        Implementation of `coroutine.wrap` that handles async polling properly.

        Defers onto the scheduler queue if the thread calls an async function.
    */
    pub wrap: LuaFunction,
    /**
        Resumes a function / thread once instantly, and runs until first yield.

        Spawns onto the scheduler queue if not completed.
    */
    pub spawn: LuaFunction,
    /**
        Defers a function / thread onto the scheduler queue.

        Does not resume instantly, only adds to the queue.
    */
    pub defer: LuaFunction,
    /**
        Cancels a function / thread, removing it from the queue.
    */
    pub cancel: LuaFunction,
    /**
        Exits the scheduler, stopping all other threads and closing the scheduler.

        Yields the calling thread to ensure that it does not continue.
    */
    pub exit: LuaFunction,
}

impl Functions {
    /**
        Creates a new collection of Lua functions that may be called to interact with a [`Scheduler`].

        # Errors

        Errors when out of memory, or if default Lua globals are missing.

        # Panics

        Panics when the given [`Lua`] instance does not have an attached [`Scheduler`].
    */
    pub fn new(lua: Lua) -> LuaResult<Self> {
        // Several standard libraries ask for scheduler functions on the same
        // Lua state. Creating them compiles a batch of Lua helper chunks and
        // wires up closures over the state's queues, and the result is
        // stateless - one cached set per state is enough. The GenuineResume
        // probe below is likewise a one-time cost.
        if let Some(existing) = lua.app_data_ref::<Functions>() {
            return Ok((*existing).clone());
        }

        let spawn_queue = lua
            .app_data_ref::<SpawnedThreadQueue>()
            .expect(ERR_METADATA_NOT_ATTACHED)
            .clone();
        let defer_queue = lua
            .app_data_ref::<DeferredThreadQueue>()
            .expect(ERR_METADATA_NOT_ATTACHED)
            .clone();
        let error_callback = lua
            .app_data_ref::<ThreadErrorCallback>()
            .expect(ERR_METADATA_NOT_ATTACHED)
            .clone();
        let thread_map = lua
            .app_data_ref::<ThreadMap>()
            .expect(ERR_METADATA_NOT_ATTACHED)
            .clone();

        // Capture the genuine `coroutine.resume` before it is overwritten.
        // Reuse the captured value on later calls (multiple libraries each
        // call `Functions::new` on the same Lua state).
        //
        // WARNING: some callers inject our own wrapper into
        // `coroutine.resume` BEFORE the first `Functions::new` here (e.g.
        // sol-std-task / scheduler examples call `inject_compat` first).
        // Capturing that wrapper as "genuine" makes core_resume recurse:
        // wrapper -> core_resume -> wrapper ... and the thread never runs
        // (guest sees `resume1: <function>`). Detect our own wrappers by
        // their `=__scheduler_resume` chunk name via debug.info and fall
        // back to `LuaThread::resume` semantics by unwrapping one level:
        // a wrapper's environment holds `core_resume`, which is itself a
        // Rust closure over the captured genuine — but if THAT capture was
        // also poisoned we loop forever. Robust fix: probe the candidate:
        // genuine resume of a fresh thread must return Boolean(true/false)
        // as first value; a scheduler wrapper returns a function (its
        // `core_resume` env return) or errors. If poisoned, use
        // `LuaThread::resume` directly in core_resume (handled below via
        // the `genuine_is_poisoned` flag).
        let genuine_resume = if let Some(existing) = lua.app_data_ref::<GenuineResume>() {
            existing.0.clone()
        } else {
            let genuine = lua
                .globals()
                .get::<LuaTable>("coroutine")?
                .get::<LuaFunction>("resume")?;
            lua.set_app_data(GenuineResume(genuine.clone()));
            genuine
        };
        let genuine_is_poisoned = {
            // Probe: resume a trivial thread through the candidate.
            // Genuine: returns (true) or (false, err) with Boolean first.
            // Scheduler wrapper (poisoned capture): returns a Function
            // (core_resume env function) or misbehaves. Use a throwaway
            // thread so guest-visible state is unaffected.
            let probe_ok = (|| -> LuaResult<bool> {
                let co: LuaFunction = lua
                    .globals()
                    .get::<LuaTable>("coroutine")?
                    .get::<LuaFunction>("create")?;
                let thread: LuaThread =
                    co.call((lua.create_function(|_, ()| Ok(LuaValue::Nil))?,))?;
                let res: LuaMultiValue = genuine_resume.call((thread, LuaMultiValue::new()))?;
                Ok(matches!(res.into_vec().first(), Some(LuaValue::Boolean(_))))
            })()
            .unwrap_or(false);
            !probe_ok
        };

        install_clock_globals(&lua)?;

        let resume_queue = defer_queue.clone();
        let resume_map = thread_map.clone();
        let genuine_for_resume = genuine_resume.clone();
        // NOTE: Resume through the genuine Luau implementation so that error
        // objects pass through by identity and authored `error(msg, 0)`
        // messages do not gain a location prefix or traceback. The async
        // `POLL_PENDING` sentinel still surfaces as the first yielded value
        // and is detected exactly as with `LuaThread::resume`.
        let core_resume =
            lua.create_function(move |lua, (thread, args): (LuaThread, LuaMultiValue)| {
                let _span = tracing::trace_span!("Scheduler::fn_resume").entered();
                // If the captured "genuine" resume turned out to be our own
                // wrapper (poisoned capture, see above), bypass it entirely
                // and resume via mlua directly.
                let res: LuaMultiValue = if genuine_is_poisoned {
                    match thread.resume::<LuaMultiValue>(&args) {
                        Ok(v) => {
                            let mut vals = vec![LuaValue::Boolean(true)];
                            vals.extend(v.into_vec());
                            LuaMultiValue::from_vec(vals)
                        }
                        Err(e) => {
                            let mut vals = vec![LuaValue::Boolean(false)];
                            vals.push(LuaValue::String(lua.create_string(e.to_string())?));
                            LuaMultiValue::from_vec(vals)
                        }
                    }
                } else {
                    // By-reference arguments are pushed onto the stack as-is;
                    // the owned thread and multi stay available for the
                    // pending requeue and the status check.
                    genuine_for_resume.call((&thread, &args))?
                };
                // Keep the results in their MultiValue (a VecDeque) and only
                // touch it when the pending path has to rewrite the reply:
                // the genuine resume already returns exactly `true, ...` or
                // `false, err`, which is the documented contract, so the
                // common path hands the same buffer straight back.
                let mut values = res;
                match values.front() {
                    Some(LuaValue::Boolean(true)) => {
                        if values.get(1).is_some_and(is_poll_pending) {
                            // Pending, defer to scheduler and return nil
                            resume_queue.push_item(lua, &thread, args)?;
                            values.clear();
                            values.push_back(LuaValue::Nil);
                            values.push_front(LuaValue::Boolean(true));
                        } else if thread.status() != LuaThreadStatus::Resumable {
                            // Not pending, store the value if thread is done.
                            // The clone only happens for tracked threads -
                            // the values are still returned below.
                            let id = ThreadId::from(&thread);
                            resume_map.insert_if_tracked_with(id, || {
                                let mut stored = values.clone();
                                stored.pop_front();
                                Ok(stored)
                            });
                        }
                        Ok(values)
                    }
                    _ => {
                        // Preserve the original error object (identity and
                        // level-0 string form) for the Lua caller.
                        values.pop_front(); // discard the `false` flag
                        let err_value = values.pop_front().unwrap_or(LuaValue::Nil);
                        let id = ThreadId::from(&thread);
                        resume_map.insert_if_tracked_with(id, || {
                            Err(LuaError::runtime(error_value_to_string(&err_value)))
                        });
                        values.clear();
                        values.push_back(err_value);
                        values.push_front(LuaValue::Boolean(false));
                        Ok(values)
                    }
                }
            })?;

        let resume_env = lua.create_table_from(vec![
            ("core_resume", core_resume.clone()),
            ("error", lua.globals().get::<LuaFunction>("error")?),
            ("select", lua.globals().get::<LuaFunction>("select")?),
            ("type", lua.globals().get::<LuaFunction>("type")?),
        ])?;
        let resume = lua
            .load(RESUME_IMPL_LUA)
            .set_name("=__scheduler_resume")
            .set_environment(resume_env)
            .call::<LuaFunction>(())?;

        let wrap_env = lua.create_table_from(vec![
            ("core_resume", core_resume),
            ("error", lua.globals().get::<LuaFunction>("error")?),
            ("select", lua.globals().get::<LuaFunction>("select")?),
            ("type", lua.globals().get::<LuaFunction>("type")?),
            ("unpack", lua.globals().get::<LuaFunction>("unpack")?),
            (
                "create",
                lua.globals()
                    .get::<LuaTable>("coroutine")?
                    .get::<LuaFunction>("create")?,
            ),
        ])?;
        let wrap = lua
            .load(WRAP_IMPL_LUA)
            .set_name("=__scheduler_wrap")
            .set_environment(wrap_env)
            .call::<LuaFunction>(())?;

        let spawn_map = thread_map.clone();
        let core_spawn = lua.create_function(
            move |lua, (tof, args): (LuaThreadOrFunction, LuaMultiValue)| {
                let _span = tracing::trace_span!("Scheduler::fn_spawn").entered();
                let thread = tof.into_thread(lua)?;
                if thread.status() == LuaThreadStatus::Resumable {
                    // NOTE: We need to resume the thread once instantly for correct behavior,
                    // and only if we get the pending value back we can spawn to async executor
                    match thread.resume::<LuaMultiValue>(&args) {
                        Ok(v) => {
                            if v.front().is_some_and(is_poll_pending) {
                                spawn_queue.push_item(lua, &thread, args)?;
                            } else {
                                // Not pending, store the value if thread is done
                                if thread.status() != LuaThreadStatus::Resumable {
                                    let id = ThreadId::from(&thread);
                                    spawn_map.insert_if_tracked(id, Ok(v));
                                }
                            }
                        }
                        Err(e) => {
                            error_callback.call(&e);
                            // Not pending, store the error
                            let id = ThreadId::from(&thread);
                            spawn_map.insert_if_tracked(id, Err(e));
                        }
                    }
                }
                Ok(thread)
            },
        )?;

        let spawn_env = lua.create_table_from(vec![
            ("core_spawn", core_spawn),
            ("error", lua.globals().get::<LuaFunction>("error")?),
            ("select", lua.globals().get::<LuaFunction>("select")?),
            ("type", lua.globals().get::<LuaFunction>("type")?),
        ])?;
        let spawn = lua
            .load(SPAWN_IMPL_LUA)
            .set_name("=__scheduler_spawn")
            .set_environment(spawn_env)
            .call::<LuaFunction>(())?;

        let core_defer = lua.create_function(
            move |lua, (tof, args): (LuaThreadOrFunction, LuaMultiValue)| {
                let _span = tracing::trace_span!("Scheduler::fn_defer").entered();
                let thread = tof.into_thread(lua)?;
                if thread.status() == LuaThreadStatus::Resumable {
                    defer_queue.push_item(lua, &thread, args)?;
                }
                Ok(thread)
            },
        )?;

        let defer_env = lua.create_table_from(vec![
            ("core_defer", core_defer),
            ("error", lua.globals().get::<LuaFunction>("error")?),
            ("select", lua.globals().get::<LuaFunction>("select")?),
            ("type", lua.globals().get::<LuaFunction>("type")?),
        ])?;
        let defer = lua
            .load(DEFER_IMPL_LUA)
            .set_name("=__scheduler_defer")
            .set_environment(defer_env)
            .call::<LuaFunction>(())?;

        let close = lua
            .globals()
            .get::<LuaTable>("coroutine")?
            .get::<LuaFunction>("close")?;
        let close_key = lua.create_registry_value(close)?;
        let core_cancel = lua.create_function(move |lua, thread: LuaThread| {
            let _span = tracing::trace_span!("Scheduler::fn_cancel").entered();
            let close: LuaFunction = lua.registry_value(&close_key)?;
            match close.call(thread) {
                Err(LuaError::CoroutineUnresumable) | Ok(()) => Ok(()),
                Err(e) => Err(e),
            }
        })?;

        let cancel_env = lua.create_table_from(vec![
            ("core_cancel", core_cancel),
            ("error", lua.globals().get::<LuaFunction>("error")?),
            ("select", lua.globals().get::<LuaFunction>("select")?),
            ("type", lua.globals().get::<LuaFunction>("type")?),
        ])?;
        let cancel = lua
            .load(CANCEL_IMPL_LUA)
            .set_name("=__scheduler_cancel")
            .set_environment(cancel_env)
            .call::<LuaFunction>(())?;

        let exit_env = lua.create_table_from(vec![
            (
                "exit",
                lua.create_function(|lua, code: Option<u8>| {
                    let _span = tracing::trace_span!("Scheduler::fn_exit").entered();
                    let code = code.unwrap_or_default();
                    lua.set_exit_code(code);
                    Ok(())
                })?,
            ),
            (
                "yield",
                lua.globals()
                    .get::<LuaTable>("coroutine")?
                    .get::<LuaFunction>("yield")?,
            ),
        ])?;
        let exit = lua
            .load(EXIT_IMPL_LUA)
            .set_name("=__scheduler_exit")
            .set_environment(exit_env)
            .into_function()?;

        let functions = Self {
            resume,
            wrap,
            spawn,
            defer,
            cancel,
            exit,
        };
        lua.set_app_data(functions.clone());
        Ok(functions)
    }
}

impl Functions {
    /**
        Injects [`Scheduler`]-compatible functions into the given [`Lua`] instance.

        This will overwrite the following functions:

        - `coroutine.resume`
        - `coroutine.wrap`

        # Errors

        Errors when out of memory, or if default Lua globals are missing.
    */
    pub fn inject_compat(&self, lua: &Lua) -> LuaResult<()> {
        let co: LuaTable = lua.globals().get("coroutine")?;
        co.set("resume", self.resume.clone())?;
        co.set("wrap", self.wrap.clone())?;
        Ok(())
    }
}
