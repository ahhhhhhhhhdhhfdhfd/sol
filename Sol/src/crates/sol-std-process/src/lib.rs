#![allow(clippy::cargo_common_metadata)]

use std::{
    env::consts::{ARCH, OS},
    path::{MAIN_SEPARATOR, Path},
};

use mlua::prelude::*;
use mlua_luau_scheduler::Functions;

use sol_utils::{
    TableBuilder,
    path::get_current_dir,
    process::{ProcessArgs, ProcessEnv},
};

mod args;
mod create;
mod env;
mod exec;
mod options;
mod sys;

use self::env::EnvEdits;
use self::options::{ProcessSpawnOptions, resolve_existing_dir};

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

const EXIT_IMPL_WRAPPER: &str = r#"
return function(code)
    if code == nil then
        exit(0)
        return
    end
    local code_type = type(code)
    if code_type ~= "number" then
        error("invalid argument #1 to 'exit' (number expected, got " .. code_type .. ")", 1)
    end
    if code ~= code or code == math.huge or code == -math.huge then
        error("invalid argument #1 to 'exit' (number must be finite)", 1)
    end
    if code % 1 ~= 0 then
        error("invalid argument #1 to 'exit' (number has no integer representation)", 1)
    end
    -- Exit codes are one byte at the OS boundary, wrap like C exit().
    exit(code % 256)
end
"#;

/**
    Returns a string containing type definitions for the `process` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Creates the `process` standard library module.

    # Errors

    Errors when out of memory.
*/
#[allow(clippy::missing_panics_doc)]
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let cwd_str = format_dir(&get_current_dir());

    // Create constants for OS & processor architecture
    let os = lua.create_string(OS.to_lowercase())?;
    let arch = lua.create_string(ARCH.to_lowercase())?;
    let endianness = lua.create_string(if cfg!(target_endian = "big") {
        "big"
    } else {
        "little"
    })?;

    // Extract stored userdatas for args + env, the runtime struct
    // should always contain and then provide through lua app data
    let (process_args, process_env) = {
        let process_args = lua
            .app_data_ref::<ProcessArgs>()
            .ok_or_else(|| LuaError::runtime("Missing process args in Lua app data"))?;
        let process_env = lua
            .app_data_ref::<ProcessEnv>()
            .ok_or_else(|| LuaError::runtime("Missing process env in Lua app data"))?;
        let process_args: ProcessArgs = process_args.clone();
        let process_env: ProcessEnv = process_env.clone();
        (process_args, process_env)
    };

    let args_table = args::create_args_table(&lua, process_args)?;

    // Environment edits are tracked as a delta from the OS environment,
    // so a child only receives the variables that changed instead of a
    // rebuilt environment block.
    let env_edits = env::EnvEdits::default();
    let env_table = env::create_env_table(&lua, process_env, env_edits.clone())?;

    // Create our process exit function, the scheduler crate provides this
    let fns = Functions::new(lua.clone())?;
    let process_exit = create_exit_function(&lua, fns.exit)?;

    // Spawn functions share the delta of edits made through `process.env`
    let exec_edits = env_edits.clone();
    let process_exec_fn = lua.create_async_function(
        move |lua, (program, args, options): (String, ProcessArgs, ProcessSpawnOptions)| {
            process_exec(lua, program, args, options, exec_edits.clone())
        },
    )?;

    let create_edits = env_edits;
    let process_create_fn = lua.create_function(
        move |lua, (program, args, options): (String, ProcessArgs, ProcessSpawnOptions)| {
            process_create(lua, program, args, options, create_edits.clone())
        },
    )?;

    let pid = std::process::id();
    let ppid = sys::parent_pid();

    // Create the full process table
    TableBuilder::new(lua)?
        .with_value("os", os)?
        .with_value("arch", arch)?
        .with_value("endianness", endianness)?
        .with_value("args", args_table)?
        .with_value("cwd", cwd_str)?
        .with_value("env", env_table)?
        .with_value("pid", pid)?
        .with_value("ppid", ppid)?
        .with_value("exit", process_exit)?
        .with_function("chdir", process_chdir)?
        .with_value("exec", process_exec_fn)?
        .with_value("create", process_create_fn)?
        .build_readonly()
}

fn format_dir(dir: &Path) -> String {
    let mut dir = dir.to_str().expect("cwd should be valid UTF-8").to_string();
    if !dir.ends_with(MAIN_SEPARATOR) {
        dir.push(MAIN_SEPARATOR);
    }
    dir
}

fn create_exit_function(lua: &Lua, exit: LuaFunction) -> LuaResult<LuaFunction> {
    let env = TableBuilder::new(lua.clone())?
        .with_value("exit", exit)?
        .with_value("error", lua.globals().get::<LuaFunction>("error")?)?
        .with_value("type", lua.globals().get::<LuaFunction>("type")?)?
        .with_value("math", lua.globals().get::<LuaTable>("math")?)?
        .build()?;

    lua.load(EXIT_IMPL_WRAPPER)
        .set_name("=__process_exit")
        .set_environment(env)
        .call::<LuaFunction>(())
}

fn process_chdir(_: &Lua, path: String) -> LuaResult<String> {
    let path = resolve_existing_dir(&path, "argument #1 to 'chdir'")?;
    std::env::set_current_dir(&path).into_lua_err()?;
    Ok(format_dir(&get_current_dir()))
}

async fn process_exec(
    lua: Lua,
    program: String,
    args: ProcessArgs,
    options: ProcessSpawnOptions,
    edits: EnvEdits,
) -> LuaResult<LuaTable> {
    let stdio = options.stdio.clone();
    let stdin = stdio.stdin.data().map(<[u8]>::to_vec);
    let stdout = stdio.stdout;
    let stderr = stdio.stderr;

    let child = options
        .into_command(program, args, &edits)
        .stdin(stdio.stdin.as_stdio_for_exec())
        .stdout(stdout.as_stdio())
        .stderr(stderr.as_stdio())
        .spawn()?;

    exec::exec(lua, child, stdin, stdout, stderr).await
}

fn process_create(
    lua: &Lua,
    program: String,
    args: ProcessArgs,
    options: ProcessSpawnOptions,
    edits: EnvEdits,
) -> LuaResult<LuaValue> {
    let stdio = options.stdio.clone();
    if stdio.stdin.data().is_some() {
        return Err(LuaError::runtime(
            "process.create does not accept stdin data - write to the returned child's stdin",
        ));
    }

    let child = options
        .into_command(program, args, &edits)
        .stdin(stdio.stdin.as_stdio_for_create())
        .stdout(stdio.stdout.as_stdio_for_create())
        .stderr(stdio.stderr.as_stdio_for_create())
        .spawn()?;

    create::Child::new(lua, child).into_lua(lua)
}
