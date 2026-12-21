#![allow(clippy::cargo_common_metadata)]

use std::{
    io::{IsTerminal, Stdin, stderr, stdin, stdout},
    sync::{Arc, LazyLock},
};

use mlua::prelude::*;
use mlua_luau_scheduler::LuaSpawnExt;

use async_lock::Mutex as AsyncMutex;
use blocking::Unblock;
use futures_lite::{io::BufReader, prelude::*};

use sol_utils::{
    TableBuilder,
    fmt::{ValueFormatConfig, pretty_format_multi_value},
};

mod prompt;
mod style_and_color;

use self::prompt::{PromptArguments, PromptResult, prompt, validator_accepted};
use self::style_and_color::{ColorKind, StyleKind, strip_ansi};

const FORMAT_CONFIG: ValueFormatConfig = ValueFormatConfig::new()
    .with_max_depth(4)
    .with_colors_enabled(false);

static STDIN: LazyLock<Arc<AsyncMutex<BufReader<Unblock<Stdin>>>>> = LazyLock::new(|| {
    let stdin = Unblock::new(stdin());
    let reader = BufReader::new(stdin);
    Arc::new(AsyncMutex::new(reader))
});

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/**
    Returns a string containing type definitions for the `stdio` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Creates the `stdio` standard library module.

    # Errors

    Errors when out of memory.
*/
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    // Capture the original `tostring` so a guest replacing the global cannot
    // change how write/ewrite format values, matching genuine `print`.
    let tostring: LuaFunction = lua.globals().get("tostring")?;
    let write_tostring = tostring.clone();
    let ewrite_tostring = tostring;
    TableBuilder::new(lua)?
        .with_function("color", stdio_color)?
        .with_function("style", stdio_style)?
        .with_function("colorTty", stdio_color_tty)?
        .with_function("styleTty", stdio_style_tty)?
        .with_function("stripAnsi", stdio_strip_ansi)?
        .with_function("isTerminal", stdio_is_terminal)?
        .with_function("format", stdio_format)?
        .with_async_function("write", move |_lua: Lua, args: LuaMultiValue| {
            let tostring = write_tostring.clone();
            async move { stdio_write(tostring, args).await }
        })?
        .with_async_function("ewrite", move |_lua: Lua, args: LuaMultiValue| {
            let tostring = ewrite_tostring.clone();
            async move { stdio_ewrite(tostring, args).await }
        })?
        .with_async_function("flush", |_: Lua, ()| async move { stdio_flush().await })?
        .with_async_function("eflush", |_: Lua, ()| async move { stdio_eflush().await })?
        .with_async_function("readLine", stdio_read_line)?
        .with_async_function("readAll", stdio_read_all)?
        .with_async_function("readToEnd", stdio_read_to_end)?
        .with_async_function("readNumber", stdio_read_number)?
        .with_async_function("prompt", stdio_prompt)?
        .build_readonly()
}

fn stdio_color(lua: &Lua, color: ColorKind) -> LuaResult<LuaValue> {
    color.ansi_escape_sequence().into_lua(lua)
}

fn stdio_style(lua: &Lua, style: StyleKind) -> LuaResult<LuaValue> {
    style.ansi_escape_sequence().into_lua(lua)
}

fn stdio_color_tty(lua: &Lua, color: ColorKind) -> LuaResult<LuaValue> {
    let sequence = if stdout().is_terminal() {
        color.ansi_escape_sequence()
    } else {
        ""
    };
    sequence.into_lua(lua)
}

fn stdio_style_tty(lua: &Lua, style: StyleKind) -> LuaResult<LuaValue> {
    let sequence = if stdout().is_terminal() {
        style.ansi_escape_sequence()
    } else {
        ""
    };
    sequence.into_lua(lua)
}

fn stdio_strip_ansi(_: &Lua, text: String) -> LuaResult<String> {
    Ok(strip_ansi(&text))
}

fn stdio_is_terminal(lua: &Lua, (): ()) -> LuaResult<LuaTable> {
    TableBuilder::new(lua.clone())?
        .with_value("stdin", stdin().is_terminal())?
        .with_value("stdout", stdout().is_terminal())?
        .with_value("stderr", stderr().is_terminal())?
        .build()
}

fn stdio_format(_: &Lua, args: LuaMultiValue) -> LuaResult<String> {
    Ok(pretty_format_multi_value(&args, &FORMAT_CONFIG))
}

/**
    Formats values the way genuine Luau `print` does: every value goes through
    the original `tostring` (honoring `__tostring`), joined with a single tab.
*/
fn format_args(tostring: &LuaFunction, args: LuaMultiValue) -> LuaResult<String> {
    let mut parts = Vec::with_capacity(args.len());
    for value in args {
        parts.push(tostring.call::<String>(value)?);
    }
    Ok(parts.join("\t"))
}

async fn stdio_write(tostring: LuaFunction, args: LuaMultiValue) -> LuaResult<()> {
    let text = format_args(&tostring, args)?;
    let mut stdout = Unblock::new(stdout());
    stdout.write_all(text.as_bytes()).await?;
    stdout.flush().await?;
    Ok(())
}

async fn stdio_ewrite(tostring: LuaFunction, args: LuaMultiValue) -> LuaResult<()> {
    let text = format_args(&tostring, args)?;
    let mut stderr = Unblock::new(stderr());
    stderr.write_all(text.as_bytes()).await?;
    stderr.flush().await?;
    Ok(())
}

async fn stdio_flush() -> LuaResult<()> {
    let mut stdout = Unblock::new(stdout());
    stdout.flush().await?;
    Ok(())
}

async fn stdio_eflush() -> LuaResult<()> {
    let mut stderr = Unblock::new(stderr());
    stderr.flush().await?;
    Ok(())
}

async fn stdio_read_line(lua: Lua, (): ()) -> LuaResult<LuaString> {
    let mut string = String::new();
    let mut handle = STDIN.lock_arc().await;
    handle.read_line(&mut string).await?;
    lua.create_string(&string)
}

async fn stdio_read_all(lua: Lua, (): ()) -> LuaResult<LuaString> {
    stdio_read_to_end(lua, ()).await
}

async fn stdio_read_to_end(lua: Lua, (): ()) -> LuaResult<LuaString> {
    let mut buffer = Vec::new();
    let mut handle = STDIN.lock_arc().await;
    handle.read_to_end(&mut buffer).await?;
    lua.create_string(&buffer)
}

/**
    Parses one line as a Lua number using the global `tonumber`,
    returning `nil` instead of an error when the line is not a number.
*/
fn parse_number(lua: &Lua, line: &str) -> LuaResult<Option<f64>> {
    let tonumber: LuaFunction = lua.globals().get("tonumber")?;
    tonumber.call::<Option<f64>>(line)
}

async fn stdio_read_number(lua: Lua, (): ()) -> LuaResult<Option<f64>> {
    let mut line = String::new();
    {
        let mut handle = STDIN.lock_arc().await;
        handle.read_line(&mut line).await?;
    }
    parse_number(&lua, &line)
}

async fn stdio_prompt(lua: Lua, args: PromptArguments) -> LuaResult<PromptResult> {
    // Bound retries so a validator that never accepts cannot spin forever,
    // and so a closed stdin cannot turn into an infinite loop.
    const MAX_ATTEMPTS: usize = 100;

    let PromptArguments { options, validator } = args;
    let Some(validator) = validator else {
        return lua
            .spawn_blocking(move || prompt(options))
            .await
            .into_lua_err();
    };

    for attempt in 1..=MAX_ATTEMPTS {
        let options = options.clone();
        let result = lua
            .spawn_blocking(move || prompt(options))
            .await
            .into_lua_err()?;
        let value = result.clone().into_lua(&lua)?;
        let verdict: LuaValue = validator.call(value)?;
        if validator_accepted(&verdict) {
            return Ok(result);
        }
        if attempt == MAX_ATTEMPTS {
            break;
        }
        eprintln!("Invalid input, please try again.");
    }
    Err(LuaError::runtime(format!(
        "prompt validation failed after {MAX_ATTEMPTS} attempts"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_args_joins_like_print() {
        let lua = Lua::new();
        let tostring: LuaFunction = lua.globals().get("tostring").unwrap();
        let args = LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string("a").unwrap()),
            LuaValue::Number(1.5),
            LuaValue::Boolean(true),
            LuaValue::Nil,
        ]);
        assert_eq!(format_args(&tostring, args).unwrap(), "a\t1.5\ttrue\tnil");
        assert_eq!(format_args(&tostring, LuaMultiValue::new()).unwrap(), "");
    }

    #[test]
    fn format_args_honors_tostring_metamethod() {
        let lua = Lua::new();
        let tostring: LuaFunction = lua.globals().get("tostring").unwrap();
        let value: LuaValue = lua
            .load(
                r#"
                local t = setmetatable({}, { __tostring = function() return "custom" end })
                return t
            "#,
            )
            .eval()
            .unwrap();
        let args = LuaMultiValue::from_vec(vec![value]);
        assert_eq!(format_args(&tostring, args).unwrap(), "custom");
    }

    #[test]
    fn parse_number_matches_tonumber() {
        let lua = Lua::new();
        assert_eq!(parse_number(&lua, "42").unwrap(), Some(42.0));
        assert_eq!(parse_number(&lua, " 3.5 ").unwrap(), Some(3.5));
        assert_eq!(parse_number(&lua, "0x10").unwrap(), Some(16.0));
        assert_eq!(parse_number(&lua, "abc").unwrap(), None);
        assert_eq!(parse_number(&lua, "").unwrap(), None);
    }
}
