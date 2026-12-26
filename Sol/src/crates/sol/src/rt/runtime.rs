#![allow(clippy::missing_panics_doc)]

use std::{
    ffi::OsString,
    fs as std_fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use mlua::prelude::*;
use mlua_luau_scheduler::{Functions, Scheduler};
use sol_utils::{
    path::{LuauModulePath, constants::FILE_CHUNK_PREFIX},
    process::{ProcessArgs, ProcessEnv, ProcessJitEnablement},
};

use super::{RuntimeError, RuntimeResult};

/// Keeps the collector stopped for the lifetime of the guard.
///
/// Building the initial heap (VM, globals, standard libraries) allocates in
/// one burst; collections interleaved with it mark a half-built heap that is
/// about to change again. Pausing defers that work to after startup, where
/// the first collection sees the final heap. Restarting on drop (rather than
/// at the end of the happy path) also restarts it when startup errors out.
struct GcPauseGuard<'lua> {
    lua: &'lua Lua,
}

impl<'lua> GcPauseGuard<'lua> {
    fn new(lua: &'lua Lua) -> Self {
        lua.gc_stop();
        Self { lua }
    }
}

impl Drop for GcPauseGuard<'_> {
    fn drop(&mut self) {
        self.lua.gc_restart();
    }
}

/**
    Values returned by running a Sol runtime until completion.
*/
#[derive(Debug)]
#[non_exhaustive]
pub struct RuntimeReturnValues {
    /// The exit code manually returned from the runtime, if any.
    pub code: Option<u8>,
    /// Whether any errors were thrown from threads
    /// that were not the main thread, or not.
    pub errored: bool,
    /// The final values returned by the main thread.
    pub values: LuaMultiValue,
}

impl RuntimeReturnValues {
    /**
        Returns the final, combined "status" of the runtime return values.

        If no exit code was explicitly set by either the main thread,
        or any threads it may have spawned, the status will be either:

        - `0` if no threads errored
        - `1` if any threads errored
    */
    #[must_use]
    pub fn status(&self) -> u8 {
        self.code.unwrap_or(u8::from(self.errored))
    }

    /**
        Returns whether the run was considered successful, or not.

        See [`RuntimeReturnValues::status`] for more information.
    */
    #[must_use]
    pub fn success(&self) -> bool {
        self.status() == 0
    }
}

/**
    A Sol runtime.
*/
pub struct Runtime {
    lua: Lua,
    sched: Scheduler,
    // Captured lazily on first run (see `run_inner`) unless set explicitly
    // via `with_args`/`with_env`, so `Runtime::new` does not pay for
    // `args_os()`/`vars_os()` collection up front.
    args: Option<ProcessArgs>,
    env: Option<ProcessEnv>,
    jit: ProcessJitEnablement,
    // Standard libraries are registered in the module registry once, on
    // first run; repeat runs (e.g. the REPL) must not rebuild them.
    // Only read when a `std-*` feature is enabled.
    #[allow(dead_code)]
    std_injected: bool,
}

impl Runtime {
    /**
        Creates a new Sol runtime, with a new Luau VM.

        Injects standard globals and libraries if any of the `std` features are enabled.

        # Errors

        - If out of memory or other memory-related errors occur
        - If any of the standard globals and libraries fail to inject
    */
    pub fn new() -> LuaResult<Self> {
        // Roblox's Luau fast flags first: they are process-global and must
        // be set before the VM is created so both compiler and codegen see
        // them. `SOL_ROBLOX_FFLAGS=0` keeps the stock defaults.
        sol_utils::apply_roblox_fflags();

        let lua = Lua::new();
        // Everything between here and the end of this function builds the
        // initial heap; keep the collector out of it (see `GcPauseGuard`).
        let gc_pause = GcPauseGuard::new(&lua);

        // Bootstrap code -- the scheduler helper chunks compiled below and
        // every standard library chunk built by `run_inner` -- is created
        // once and runs rarely, so it is loaded with the JIT disabled: mlua
        // eagerly native-compiles every function of a chunk at load time
        // when the JIT is on, which only pays off for code that is actually
        // hot. `run_inner` re-enables the JIT right before the guest chunk is
        // loaded, so the main script and everything it requires still gets
        // native code.
        lua.enable_jit(false);

        // Every chunk loaded into this VM -- the main script, modules loaded
        // through `require`, and the scheduler / stdlib helper chunks -- is
        // compiled through this default compiler (mlua applies it in
        // `Lua::load`). Optimization level 2 adds constant folding and
        // inlining on top of the level-1 baseline; debug level stays at its
        // default of 1 so error line numbers in tracebacks remain exact.
        // Type info level 1 records inferred local/upvalue types in the
        // bytecode for the native codegen to specialize on -- the same pair
        // Luau's own native-compilation path uses
        // (`setCompileOptionsForNativeCompilation` in Compiler.cpp).
        lua.set_compiler(guest_compiler());

        let sched = Scheduler::new(lua.clone());
        let fns = Functions::new(lua.clone()).expect("has scheduler");

        // Overwrite some globals that are not compatible with our scheduler
        let co = lua.globals().get::<LuaTable>("coroutine")?;
        co.set("resume", fns.resume.clone())?;
        co.set("wrap", fns.wrap.clone())?;

        // Inject all the globals that are enabled
        #[cfg(any(
            feature = "std-datetime",
            feature = "std-fs",
            feature = "std-luau",
            feature = "std-net",
            feature = "std-process",
            feature = "std-regex",
            feature = "std-roblox",
            feature = "std-serde",
            feature = "std-stdio",
            feature = "std-task",
        ))]
        {
            sol_std::set_global_version(&lua, env!("CARGO_PKG_VERSION"));
            sol_std::inject_globals(lua.clone())?;
        }

        // Capture the full pre-sandbox libraries: sandbox(true) keeps only
        // the safe subset of io/debug, but a genuine Luau CLI guest and a
        // Roblox engine guest both see the full debug library (and io, where
        // the host provides it). Re-injected below after sandboxing.
        let pre_sandbox_io: LuaValue = lua.globals().get("io")?;
        // Snapshot the debug members now: sandbox(true) strips the SAME
        // table in place, so a captured reference would be empty later.
        let pre_sandbox_debug = {
            let original: LuaTable = lua.globals().get("debug")?;
            let snapshot = lua.create_table()?;
            for pair in original.pairs() {
                let (k, v): (LuaValue, LuaValue) = pair?;
                snapshot.set(k, v)?;
            }
            snapshot
        };

        // Sandbox the Luau VM and make it go zooooooooom
        lua.sandbox(true)?;

        // `lua.sandbox(true)` freezes the real globals table (including
        // every standard library table) and gives the main thread a proxy
        // environment table whose metatable `__index` field points at those
        // frozen globals. Left as-is, guest-visible globals only resolve
        // through that `__index` chain: `rawget(getfenv(0), "print")` and
        // `rawget(getfenv(0), "_VERSION")` are nil, `pairs(getfenv(0))`
        // walks almost nothing, and a `_G` injected as a fresh table here
        // diverges from `getfenv(0)` (identity and write-through both
        // broken). Materialize the frozen globals as raw fields of the
        // thread environment (same values, same identities) and alias `_G`
        // to the environment table itself, matching a genuine script
        // environment: `getfenv(0) == _G`, the standard globals are raw
        // fields, and writes through either route are visible via the other.
        {
            let env = lua.globals();
            if let Some(metatable) = env.metatable()
                && let Ok(frozen_globals) = metatable.get::<LuaTable>("__index")
            {
                // Raw writes on purpose: this loop materializes plain fields
                // of the environment table, it must never route through a
                // `__newindex` the sandbox metatable may grow later.
                for pair in frozen_globals.pairs() {
                    let (key, value): (LuaValue, LuaValue) = pair?;
                    env.raw_set(key, value)?;
                }
            }
            // Alias `_G` last, overwriting the frozen pre-sandbox `_G`
            // copy materialized above.
            env.set("_G", env.clone())?;

            // Restore the full debug library (the sandbox keeps only
            // info+traceback) and io when the host had it. The snapshot
            // taken above is already a fresh table holding the original
            // functions, so it is installed directly - copying it into yet
            // another table would just duplicate every entry.
            // raw_set: these keys have no raw field yet, and the sandbox
            // __newindex would swallow a plain set.
            env.raw_set("debug", pre_sandbox_debug)?;
            if !pre_sandbox_io.is_nil() {
                env.raw_set("io", pre_sandbox_io)?;
            }
        }

        drop(gc_pause);

        Ok(Self {
            lua,
            sched,
            args: None,
            env: None,
            jit: ProcessJitEnablement::default(),
            std_injected: false,
        })
    }

    /**
        Sets arguments to give in `process.args` for Sol scripts.

        By default, `std::env::args_os()` is used.
    */
    #[must_use]
    pub fn with_args<A, S>(mut self, args: A) -> Self
    where
        A: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args = Some(args.into_iter().map(Into::into).collect());
        self
    }

    /**
        Sets environment values to give in `process.env` for Sol scripts.

        By default, `std::env::vars_os()` is used.
    */
    #[must_use]
    pub fn with_env<E, K, V>(mut self, env: E) -> Self
    where
        E: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        self.env = Some(env.into_iter().map(|(k, v)| (k.into(), v.into())).collect());
        self
    }

    /**
        Enables or disables JIT compilation.
    */
    #[must_use]
    pub fn with_jit<J>(mut self, jit_status: J) -> Self
    where
        J: Into<ProcessJitEnablement>,
    {
        self.jit = jit_status.into();
        self
    }

    /**
        Adds a custom library to the runtime, making it available through `require`.

        # Example Usage

        First, create a library as such:

        ```rs
        Runtime::new().with_lib("@myalias/mylib", |lua| {
            let t = lua.create_table()?;
            let f = lua.create_function(|lua| {
                println!("bar");
                Ok(())
            })?;

            t.set("foo", f)?;

            Ok(t)
        });
        ```

        Then, use it in Lua:

        ```luau
        local lib = require("@myalias/mylib")

        lib.foo() --> "bar"
        ```

        # Errors

        Returns an error if:

        - The library name does not start with `@`
        - The library uses the reserved `sol` alias
        - The library uses the reserved `self` alias
        - The provided `make_lib` function errors
    */
    pub fn with_lib<S, F>(self, name: S, make_lib: F) -> RuntimeResult<Self>
    where
        S: AsRef<str>,
        F: FnOnce(&Lua) -> LuaResult<LuaValue>,
    {
        let name = name.as_ref().trim();

        if !name.starts_with('@') {
            return Err(RuntimeError::from(LuaError::external(
                "Library names must start with '@'",
            )));
        }
        if name.starts_with("@sol/") {
            return Err(RuntimeError::from(LuaError::external(
                "Library names must not start with '@sol/'",
            )));
        }
        if name.starts_with("@self/") {
            return Err(RuntimeError::from(LuaError::external(
                "Library names must not start with '@self/'",
            )));
        }

        let lib = make_lib(&self.lua)?;
        self.lua.register_module(name, lib)?;

        Ok(self)
    }

    /**
        Runs some kind of custom input, inside of the current runtime.

        For any input that is a real module or file path, [`run_file`] should
        be used instead, since when using this method, any file requires will
        fail. Requires for standard libraries and custom libraries will work.

        # Errors

        Returns an error if:

        - The script fails to run (not if the script itself errors)
    */
    pub async fn run_custom(
        &mut self,
        chunk_name: impl AsRef<str>,
        chunk_contents: impl AsRef<[u8]>,
    ) -> RuntimeResult<RuntimeReturnValues> {
        let chunk_name = format!("={}", chunk_name.as_ref());
        self.run_inner(chunk_name, chunk_contents).await
    }

    /**
        Runs a file at the given file or module path, inside of the current runtime.

        # Errors

        Returns an error if:

        - The file does not exist or can not be read
        - The script fails to run (not if the script itself errors)
    */
    pub async fn run_file(
        &mut self,
        path: impl Into<PathBuf>,
    ) -> RuntimeResult<RuntimeReturnValues> {
        /*
            For calls to `require` to resolve properly, we must:

            1. Strip any lua/luau extensions, as well as "init" file
               segments from the path.
            2. Resolve any given file path to the respective "module"
               path according to the require-by-string specification.

            After doing this, we should end up with both:

            - A source (module path)
            - A target (file path)

            If the given path was already a valid module path,
            this should be a no-op.
        */
        let module_or_file_path = LuauModulePath::strip(path);
        let module_path = LuauModulePath::resolve(&module_or_file_path)
            .map_err(|e| LuaError::external(format!("{e:?}")))
            .with_context(|_| {
                format!(
                    "Failed to read file at path \"{}\"",
                    module_or_file_path.display()
                )
            })?;

        // std::fs, not async_fs: this read happens before the scheduler
        // starts, so dispatching it to the blocking thread pool only adds a
        // thread spawn and a channel round-trip to startup.
        let contents = std::fs::read(module_path.target())
            .into_lua_err()
            .with_context(|_| {
                format!("Failed to read file at path \"{}\"", module_path.target())
            })?;

        let module_name = format!("{FILE_CHUNK_PREFIX}{module_path}");
        self.run_inner(module_name, sol_utils::script_source(&contents))
            .await
    }

    async fn run_inner(
        &mut self,
        chunk_name: impl AsRef<str>,
        chunk_contents: impl AsRef<[u8]>,
    ) -> RuntimeResult<RuntimeReturnValues> {
        // Add error callback to format errors nicely + store status
        let got_any_error = Arc::new(AtomicBool::new(false));
        let got_any_inner = Arc::clone(&got_any_error);
        self.sched.set_error_callback(move |e| {
            got_any_inner.store(true, Ordering::SeqCst);
            eprintln!("{}", RuntimeError::from(e));
        });

        // Store the provided args, environment variables, and jit enablement as AppData,
        // capturing the process args/env on first run if they were not set explicitly
        let args = self.args.get_or_insert_with(ProcessArgs::current).clone();
        self.lua.set_app_data(args);
        let env = self.env.get_or_insert_with(ProcessEnv::current).clone();
        self.lua.set_app_data(env);
        self.lua.set_app_data(self.jit);

        // The JIT stays disabled here (turned off in `Runtime::new`): the
        // bootstrap chunks injected below are created once and run rarely.
        // It is re-enabled right before the guest chunk is loaded, so all
        // guest code still gets native code.

        // Inject all the standard libraries that are enabled - this needs to be done after
        // storing the args/env, since some standard libraries use those during initialization
        #[cfg(any(
            feature = "std-datetime",
            feature = "std-fs",
            feature = "std-luau",
            feature = "std-net",
            feature = "std-process",
            feature = "std-regex",
            feature = "std-roblox",
            feature = "std-serde",
            feature = "std-stdio",
            feature = "std-task",
        ))]
        {
            // Register the standard libraries once; repeat runs keep the
            // already-registered module tables (and their identities)
            if !self.std_injected {
                // Same reason as in `Runtime::new`: this block allocates the
                // standard library heap in one burst.
                let _gc_pause = GcPauseGuard::new(&self.lua);
                sol_std::inject_std(self.lua.clone())?;
                self.std_injected = true;

                // `task` is a global in the genuine Luau CLI and in Roblox,
                // and `fs` is exposed globally so folder-creation-style
                // guest APIs never degrade. Both modules are registered by
                // inject_std, so this must run after it; raw_set because
                // the sandbox __newindex would swallow new keys.
                let env = self.lua.globals();
                if let Ok(require_fn) = env.get::<LuaFunction>("require") {
                    if let Ok(task_lib) = require_fn.call::<LuaValue>("@sol/task") {
                        env.raw_set("task", task_lib)?;
                    }
                    if let Ok(fs_lib) = require_fn.call::<LuaValue>("@sol/fs") {
                        // `io` is a Sol extension: Luau has no io library,
                        // this is the classic Lua file API implemented over
                        // fs for guests that expect it.
                        let io_lib = sol_std::create_io_shim(&self.lua, fs_lib.clone())?;
                        env.raw_set("io", io_lib)?;
                        env.raw_set("fs", fs_lib)?;
                    }
                }
            }
        }

        // A chunk this large is a one-shot bundle (typically a multi-megabyte
        // obfuscated script), not a hot loop: the O2 inliner and eager native
        // compilation both scale worse than the work they save on it. See
        // `HUGE_CHUNK_BYTES` and `fix_round/perf2/F1.md`.
        let is_huge = chunk_contents.as_ref().len() > HUGE_CHUNK_BYTES;

        // Enable / disable the JIT as requested, before loading guest code.
        //
        // Huge chunks are the exception: eager native compilation covers every
        // function of the chunk at load time, and on a one-shot bundle that
        // costs more than the whole interpreted run saves (measured on a 3.7 MB
        // guest chunk: 42 s with O2+JIT, 34 s with the JIT off).
        // `SOL_LUAU_JIT_FORCE=1` keeps the JIT on for them.
        let jit_enabled = self.jit.enabled() && (!is_huge || jit_forced_for_huge_chunk());
        self.lua.enable_jit(jit_enabled);
        if jit_enabled {
            // mlua leaves the codegen inliner off by default; turn it on
            // together with the JIT so compiled chunks get the inlined
            // fast paths too. This is a codegen-quality knob only -- Luau
            // guarantees the inliner does not change program semantics.
            self.lua
                .set_jit_options(LuauJitOptions::new().inliner(true));
        }

        // Load our "main" thread
        let mut main = self
            .lua
            .load(chunk_contents.as_ref())
            .set_name(chunk_name.as_ref());
        if is_huge {
            // Sol uses Luau's debuggable O1 baseline for huge chunks;
            // the O2 inliner is the pass that explodes on multi-megabyte
            // inputs. The override is per chunk, so the VM-wide default
            // stays O2 and `require`d modules are unaffected.
            main = main.set_compiler(LuaCompiler::new().set_optimization_level(1));
        }

        // Big source chunks go through the disk bytecode cache: the first
        // run compiles and stores, every later run loads the bytecode and
        // skips parse + compile entirely. `main` stays the fallback for
        // everything the cache does not handle (see the helper below).
        let cached_main =
            cached_chunk_function(&self.lua, chunk_name.as_ref(), chunk_contents.as_ref());

        // Run it on our scheduler until it and any other spawned threads complete
        let main_thread_id = match cached_main {
            Some(function) => self.sched.push_thread_back(function, ())?,
            None => self.sched.push_thread_back(main, ())?,
        };
        self.sched.run().await;

        let main_thread_values = self
            .sched
            .get_thread_result(main_thread_id)
            .unwrap_or_else(|| Ok(LuaMultiValue::new())) // Ignore missing result (interruption), we just want to extract values
            .unwrap_or_default(); // Ignore any errors from the script, we just want to extract values

        Ok(RuntimeReturnValues {
            code: self.sched.get_exit_code(),
            errored: got_any_error.load(Ordering::SeqCst),
            values: main_thread_values,
        })
    }
}

/// Size past which a guest chunk is treated as a one-shot bundle: it is
/// compiled at O1 and loaded without eager native compilation, unless
/// `SOL_LUAU_JIT_FORCE` asks for the JIT back.
const HUGE_CHUNK_BYTES: usize = 1_000_000;

/// Whether `SOL_LUAU_JIT_FORCE` asks to keep the JIT on for a huge chunk.
///
/// Falsy spellings match the `SOL_LUAU_JIT` opt-out in the CLI: unset,
/// empty, `0`, `false`, `off`, `no`. Anything else forces the JIT on.
fn jit_forced_for_huge_chunk() -> bool {
    std::env::var_os("SOL_LUAU_JIT_FORCE").is_some_and(|value| {
        let value = value.to_string_lossy();
        let value = value.trim();
        !value.is_empty()
            && !matches!(
                value.to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
    })
}

// ---------------------------------------------------------------------------
// Disk bytecode cache
//
// A big source chunk is compiled once and the resulting Luau bytecode is
// stored on disk. A repeated run of the same source then skips parse +
// compile and loads the bytecode instead. Bytecode is independent of the JIT
// mode, so one entry serves both interpreted and `--jit` runs; the compiler
// options that shaped it are part of the cache key.
// ---------------------------------------------------------------------------

/// Smallest chunk worth caching - below this the hash + file I/O cost is
/// comparable to compiling, and small files churn the cache.
const BYTECODE_CACHE_MIN_BYTES: usize = 64 * 1024;

/// Bumped whenever the key layout or the cache file format changes.
const BYTECODE_CACHE_FORMAT: &str = "sol-bytecode-1";

/// Header magic of a cached file, followed by the sha256 of the payload
/// as 64 lowercase hex bytes, then the Luau bytecode itself.
const BYTECODE_CACHE_MAGIC: &[u8; 8] = b"SOLBC001";

// The guest compiler options, also folded into the cache key. Debug level 1
// keeps line info for exact tracebacks; optimization 2 and type info 1 are
// what `Runtime::new` configures on the VM.
const GUEST_OPTIMIZATION_LEVEL: u8 = 2;
const GUEST_TYPE_INFO_LEVEL: u8 = 1;
const GUEST_DEBUG_LEVEL: u8 = 1;

fn guest_compiler() -> LuaCompiler {
    LuaCompiler::new()
        .set_optimization_level(GUEST_OPTIMIZATION_LEVEL)
        .set_type_info_level(GUEST_TYPE_INFO_LEVEL)
        .set_debug_level(GUEST_DEBUG_LEVEL)
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4,
    0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe,
    0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f,
    0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da, 0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc,
    0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1, 0xa81a_664b,
    0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070, 0x19a4_c116,
    0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7,
    0xc671_78f2,
];

const SHA256_H0: [u32; 8] = [
    0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a, 0x510e_527f, 0x9b05_688c, 0x1f83_d9ab,
    0x5be0_cd19,
];

// Same FIPS 180-4 implementation as `cli::package::sha256` (that module is
// only compiled into the CLI binary, not this library).
fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut state = SHA256_H0;

    // Padding: 0x80, zeros, then the message length in bits as big-endian u64.
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut schedule = [0_u32; 64];
        for (word, bytes) in schedule.iter_mut().zip(chunk.chunks_exact(4)) {
            *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        for index in 16..64 {
            let s0 = schedule[index - 15].rotate_right(7)
                ^ schedule[index - 15].rotate_right(18)
                ^ (schedule[index - 15] >> 3);
            let s1 = schedule[index - 2].rotate_right(17)
                ^ schedule[index - 2].rotate_right(19)
                ^ (schedule[index - 2] >> 10);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }

        // Working state: [a, b, c, d, e, f, g, h].
        let mut working = state;
        for index in 0..64 {
            let s1 = working[4].rotate_right(6)
                ^ working[4].rotate_right(11)
                ^ working[4].rotate_right(25);
            let ch = (working[4] & working[5]) ^ (!working[4] & working[6]);
            let temp1 = working[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[index])
                .wrapping_add(schedule[index]);
            let s0 = working[0].rotate_right(2)
                ^ working[0].rotate_right(13)
                ^ working[0].rotate_right(22);
            let maj = (working[0] & working[1]) ^ (working[0] & working[2]) ^ (working[1] & working[2]);
            let temp2 = s0.wrapping_add(maj);

            working[7] = working[6];
            working[6] = working[5];
            working[5] = working[4];
            working[4] = working[3].wrapping_add(temp1);
            working[3] = working[2];
            working[2] = working[1];
            working[1] = working[0];
            working[0] = temp1.wrapping_add(temp2);
        }

        for (slot, value) in state.iter_mut().zip(working) {
            *slot = slot.wrapping_add(value);
        }
    }

    let mut hex = String::with_capacity(64);
    for word in state {
        write!(&mut hex, "{word:08x}").expect("writing to a String cannot fail");
    }
    hex
}

fn bytecode_cache_disabled() -> bool {
    std::env::var_os("SOL_NO_BYTECODE_CACHE").is_some_and(|value| {
        let value = value.to_string_lossy();
        let value = value.trim();
        !value.is_empty() && value != "0"
    })
}

/// `SOL_CACHE_DIR` (used as-is) or `~/.cache/sol/bytecode`.
fn bytecode_cache_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("SOL_CACHE_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(
        PathBuf::from(home)
            .join(".cache")
            .join("sol")
            .join("bytecode"),
    )
}

fn bytecode_cache_key(source: &[u8], kind: &str, identity: &str) -> String {
    use std::fmt::Write as _;

    let luau_version = mlua::ffi::luau_version().unwrap_or("unknown");
    let roblox_fflags = std::env::var("SOL_ROBLOX_FFLAGS").unwrap_or_default();

    let mut manifest = String::with_capacity(256 + identity.len());
    manifest.push_str(BYTECODE_CACHE_FORMAT);
    manifest.push('\0');
    manifest.push_str("kind=");
    manifest.push_str(kind);
    manifest.push('\0');
    manifest.push_str("identity=");
    manifest.push_str(identity);
    manifest.push('\0');
    manifest.push_str("luau=");
    manifest.push_str(luau_version);
    manifest.push('\0');
    manifest.push_str("sol=");
    manifest.push_str(env!("CARGO_PKG_VERSION"));
    manifest.push('\0');
    let _ = write!(
        manifest,
        "opt={GUEST_OPTIMIZATION_LEVEL}\0typeinfo={GUEST_TYPE_INFO_LEVEL}\0debug={GUEST_DEBUG_LEVEL}\0fflags={roblox_fflags}\0source={}",
        sha256_hex(source),
    );
    sha256_hex(manifest.as_bytes())
}

fn read_cached_bytecode(path: &Path) -> Option<Vec<u8>> {
    let data = std_fs::read(path).ok()?;
    let header_len = BYTECODE_CACHE_MAGIC.len() + 64;
    let valid = data.len() > header_len
        && data.starts_with(&BYTECODE_CACHE_MAGIC[..])
        && sha256_hex(&data[header_len..]).as_bytes()
            == &data[BYTECODE_CACHE_MAGIC.len()..header_len];
    if !valid {
        // Truncated / corrupt entry: drop it, the caller recompiles.
        let _ = std_fs::remove_file(path);
        return None;
    }
    Some(data[header_len..].to_vec())
}

fn write_cached_bytecode(path: &Path, payload: &[u8]) {
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    let Some(parent) = path.parent() else {
        return;
    };
    if std_fs::create_dir_all(parent).is_err() {
        return;
    }

    let mut data = Vec::with_capacity(BYTECODE_CACHE_MAGIC.len() + 64 + payload.len());
    data.extend_from_slice(BYTECODE_CACHE_MAGIC);
    data.extend_from_slice(sha256_hex(payload).as_bytes());
    data.extend_from_slice(payload);

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("chunk");
    let temp = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
    ));
    if std_fs::write(&temp, &data).is_err() {
        let _ = std_fs::remove_file(&temp);
        return;
    }
    // Content-addressed, so an existing file already holds the same bytes.
    // If rename still fails (Windows refuses to replace a file another
    // process holds open), keep the existing entry and drop the temp file.
    if std_fs::rename(&temp, path).is_err() {
        let _ = std_fs::remove_file(&temp);
    }
}

/// Loads a big source chunk through the disk cache.
///
/// Returns `None` when caching does not apply (small chunk, binary input,
/// opt-out, no cache dir, unwritable cache, or the source does not compile) -
/// the caller then loads the source exactly as before, so errors and line
/// numbers are unchanged.
fn cached_chunk_function(lua: &Lua, chunk_name: &str, source: &[u8]) -> Option<LuaFunction> {
    if source.len() < BYTECODE_CACHE_MIN_BYTES || bytecode_cache_disabled() {
        return None;
    }
    // Only cache chunks we compiled from source - never re-cache bytecode.
    if matches!(lua.load(source).mode(), mlua::chunk::ChunkMode::Binary) {
        return None;
    }

    let dir = bytecode_cache_dir()?;
    let key = bytecode_cache_key(source, "main", chunk_name);
    let path = dir.join(&key[..2]).join(format!("{key}.luac"));

    if let Some(bytecode) = read_cached_bytecode(&path) {
        match lua.load(bytecode.as_slice()).set_name(chunk_name).into_function() {
            Ok(function) => return Some(function),
            Err(_) => {
                // Header/digest passed but Luau refused it (e.g. bytecode
                // from an incompatible Luau build): drop and recompile.
                let _ = std_fs::remove_file(&path);
            }
        }
    }

    let bytecode = guest_compiler().compile(source).ok()?;
    write_cached_bytecode(&path, &bytecode);
    lua.load(bytecode.as_slice())
        .set_name(chunk_name)
        .into_function()
        .ok()
}
