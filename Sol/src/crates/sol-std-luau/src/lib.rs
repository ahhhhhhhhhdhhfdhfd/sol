#![allow(clippy::cargo_common_metadata)]

use mlua::prelude::*;

use sol_utils::{process::ProcessJitEnablement, TableBuilder};

mod options;

use self::options::{LuauCompileOptions, LuauLoadOptions};

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/**
    Returns a string containing type definitions for the `luau` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Creates the `luau` standard library module.

    # Errors

    Errors when out of memory.
*/
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    TableBuilder::new(lua)?
        .with_function("compile", compile_source)?
        .with_function("load", load_source)?
        .build_readonly()
}

fn compile_source(
    lua: &Lua,
    (source, options): (LuaString, LuauCompileOptions),
) -> LuaResult<LuaString> {
    options
        .into_compiler()
        .compile(source.as_bytes())
        .and_then(|s| lua.create_string(s))
}

/// Restores the VM-wide JIT flag when dropped.
///
/// `mlua` exposes the VM-wide switch as the only per-chunk codegen control, so
/// `luau.load` toggles it around the compile. Without this guard a failed load
/// would return early and leave codegen disabled (or enabled) for every chunk
/// loaded afterwards.
struct JitRestore<'lua> {
    lua: &'lua Lua,
    enabled: bool,
}

impl Drop for JitRestore<'_> {
    fn drop(&mut self) {
        self.lua.enable_jit(self.enabled);
    }
}

/// Compiles a chunk against the calling thread's global environment.
///
/// `lua.globals()` is the environment of the thread that called into this
/// callback - in a guest script that is the script's own environment - so a
/// chunk compiled here resolves exactly the globals its caller resolves
/// (`game`, `Instance`, executor-injected names, values the script set with
/// `setfenv(0, ...)`), instead of the main thread's bare VM environment.
///
/// Compile errors are returned as messages: `loadstring`/`load` hand them
/// back to the caller as `nil, message` and never raise for invalid source.
fn compile_in_caller_environment(
    lua: &Lua,
    source: impl AsRef<[u8]>,
    chunk_name: String,
    mode: Option<mlua::chunk::ChunkMode>,
) -> Result<LuaFunction, String> {
    let mut chunk = lua
        .load(source.as_ref())
        .set_name(chunk_name)
        .set_environment(lua.globals());
    if let Some(mode) = mode {
        chunk = chunk.set_mode(mode);
    }
    chunk.into_function().map_err(|error| match error {
        LuaError::SyntaxError { message, .. } => message,
        other => other.to_string(),
    })
}

/// Builds the `nil, message` pair returned by failed loads.
fn load_failure(lua: &Lua, message: String) -> LuaResult<LuaMultiValue> {
    Ok(LuaMultiValue::from_vec(vec![
        LuaValue::Nil,
        LuaValue::String(lua.create_string(&message)?),
    ]))
}

/**
    Creates the `loadstring` global.

    `loadstring(source [, chunkname])` compiles `source` as a text chunk in
    the calling thread's environment and returns the resulting function.
    Invalid source returns `nil, message` - it never raises - and the chunk
    is compiled with the caller's globals, matching how Roblox exposes
    `loadstring` to scripts.

    # Errors

    Errors only when out of memory (or when the arguments can not be
    converted, which the Lua runtime reports as an argument error).
*/
pub fn create_loadstring_global(lua: &Lua) -> LuaResult<LuaFunction> {
    lua.create_function(|lua, (source, chunk_name): (LuaString, Option<LuaString>)| {
        let chunk_name = chunk_name
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| "=(loadstring)".to_string());
        match compile_in_caller_environment(
            lua,
            source.as_bytes(),
            chunk_name,
            Some(mlua::chunk::ChunkMode::Text),
        ) {
            Ok(function) => Ok(LuaMultiValue::from_vec(vec![LuaValue::Function(
                function,
            )])),
            Err(message) => load_failure(lua, message),
        }
    })
}

/// Reads every piece a `load` reader function returns into one source buffer.
fn read_source_pieces(reader: LuaFunction) -> Result<Vec<u8>, String> {
    let mut source = Vec::new();
    loop {
        let piece: LuaValue = reader.call(()).map_err(|error| error.to_string())?;
        match piece {
            LuaValue::Nil => break,
            LuaValue::String(piece) => {
                let bytes = piece.as_bytes();
                if bytes.is_empty() {
                    break;
                }
                source.extend_from_slice(&bytes);
            }
            other => {
                return Err(format!(
                    "reader function must return a string (got {})",
                    other.type_name()
                ));
            }
        }
    }
    Ok(source)
}

/**
    Creates the `load` global.

    `load(chunk [, chunkname])` accepts a string or a reader function, just
    like the classic Lua `load`, and behaves like [`create_loadstring_global`]:
    the chunk is compiled in the calling thread's environment and invalid
    source (or a failing reader) returns `nil, message` instead of raising.

    # Errors

    Errors only when out of memory.
*/
pub fn create_load_global(lua: &Lua) -> LuaResult<LuaFunction> {
    lua.create_function(|lua, (chunk, chunk_name): (LuaValue, Option<LuaString>)| {
        let chunk_name = chunk_name
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| "=(load)".to_string());
        let source = match chunk {
            LuaValue::String(source) => source.as_bytes().to_vec(),
            LuaValue::Function(reader) => match read_source_pieces(reader) {
                Ok(source) => source,
                Err(message) => return load_failure(lua, message),
            },
            other => {
                return load_failure(
                    lua,
                    format!(
                        "bad argument #1 to 'load' (string or function expected, got {})",
                        other.type_name()
                    ),
                );
            }
        };
        match compile_in_caller_environment(lua, source, chunk_name, None) {
            Ok(function) => Ok(LuaMultiValue::from_vec(vec![LuaValue::Function(
                function,
            )])),
            Err(message) => load_failure(lua, message),
        }
    })
}

fn load_source(
    lua: &Lua,
    (source, options): (LuaString, LuauLoadOptions),
) -> LuaResult<LuaFunction> {
    let bytes = source.as_bytes();
    let mut chunk = lua.load(bytes.as_ref()).set_name(options.debug_name);
    let env_changed = options.environment.is_some();

    if let Some(custom_environment) = options.environment {
        let environment = lua.create_table()?;

        // Inject all globals into the environment
        if options.inject_globals {
            for pair in lua.globals().pairs() {
                let (key, value): (LuaValue, LuaValue) = pair?;
                environment.raw_set(key, value)?;
            }

            if let Some(global_metatable) = lua.globals().metatable() {
                environment.set_metatable(Some(global_metatable))?;
            }
        } else if let Some(custom_metatable) = custom_environment.metatable() {
            // Since we don't need to set the global metatable,
            // we can just set a custom metatable if it exists
            environment.set_metatable(Some(custom_metatable))?;
        }

        // Initial entries are not guest assignments and must bypass __newindex.
        for pair in custom_environment.pairs() {
            let (key, value): (LuaValue, LuaValue) = pair?;
            environment.raw_set(key, value)?;
        }

        chunk = chunk.set_environment(environment);
    }

    // Enable codegen for this chunk only when asked for and when the
    // environment is the default one: a custom environment has no cached
    // imports, so codegen can never pay off there and the documented
    // behaviour is to force it off. The VM-wide JIT flag is the only
    // per-chunk codegen control mlua exposes, so it is toggled around the
    // compile and restored on every path by the guard.
    let process_jit = {
        let jit = lua
            .app_data_ref::<ProcessJitEnablement>()
            .ok_or_else(|| LuaError::runtime("Failed to get current JitStatus ref from AppData"))?;
        jit.enabled()
    };
    lua.enable_jit(options.codegen_enabled && !env_changed);
    let _restore = JitRestore {
        lua,
        enabled: process_jit,
    };

    chunk.into_function()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loadstring_returns_nil_and_message_for_invalid_source() -> LuaResult<()> {
        let lua = Lua::new();
        let loadstring = create_loadstring_global(&lua)?;

        // The standard contract: a compile failure is a value, not a raise.
        let values: LuaMultiValue = loadstring.call("local")?;
        assert!(values.get(0).is_some_and(LuaValue::is_nil));
        assert!(matches!(values.get(1), Some(LuaValue::String(_))));

        Ok(())
    }

    #[test]
    fn loadstring_compiles_in_the_caller_environment() -> LuaResult<()> {
        let lua = Lua::new();
        let loadstring = create_loadstring_global(&lua)?;

        let env = lua.create_table()?;
        env.set("loadstring", loadstring)?;
        env.set("marker", 1234)?;

        // The caller switches both its own and the thread environment, like
        // an executor-emulated script does; the chunk must resolve `marker`
        // through that environment.
        let value: LuaValue = lua
            .load(
                r#"
                    local env = ...
                    setfenv(0, env)
                    setfenv(1, env)
                    return loadstring("return marker")()
                "#,
            )
            .call(env)?;

        assert_eq!(value, LuaValue::Number(1234.0));
        Ok(())
    }

    #[test]
    fn load_accepts_a_reader_function() -> LuaResult<()> {
        let lua = Lua::new();
        let load = create_load_global(&lua)?;

        let pieces = lua.create_table()?;
        pieces.set(1, "return ")?;
        pieces.set(2, "40 + 2")?;
        let index = std::cell::Cell::new(0);
        let reader = lua.create_function(move |_, ()| {
            let next = index.get() + 1;
            index.set(next);
            pieces.get::<LuaValue>(next)
        })?;

        let chunk: LuaFunction = load.call(reader)?;
        let value: i32 = chunk.call(())?;

        assert_eq!(value, 42);
        Ok(())
    }

    #[test]
    fn load_returns_nil_and_message_for_invalid_source() -> LuaResult<()> {
        let lua = Lua::new();
        let load = create_load_global(&lua)?;

        let values: LuaMultiValue = load.call("local")?;
        assert!(values.get(0).is_some_and(LuaValue::is_nil));
        assert!(matches!(values.get(1), Some(LuaValue::String(_))));

        Ok(())
    }
}
