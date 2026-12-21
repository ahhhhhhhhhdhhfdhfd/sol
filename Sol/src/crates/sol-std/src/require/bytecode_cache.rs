//! Disk bytecode cache for big source modules loaded through `require`.
//!
//! Mirrors the main-chunk cache in `sol::rt::runtime`: the same manifest
//! (format version, Luau version, compiler options, source hash), the same
//! content-addressed layout (`<dir>/<hash[0:2]>/<hash>.luac`) and the same
//! atomic write. Only modules of at least 64 KiB are cached, and only when
//! the input is source - already-binary chunks pass through untouched.
//!
//! `SOL_CACHE_DIR` overrides the cache root (default `~/.cache/sol/bytecode`)
//! and `SOL_NO_BYTECODE_CACHE=1` disables the cache.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use mlua::prelude::*;

const MIN_BYTES: usize = 64 * 1024;
const FORMAT: &str = "sol-bytecode-2";
const MAGIC: &[u8; 8] = b"SOLBC002";
/// Length of the hex-encoded 128-bit payload hash in a cache file header.
const HASH_HEX: usize = 32;

// Must match the guest compiler configured in `Runtime::new`; they are part
// of the key, so changing them invalidates old entries.
const OPTIMIZATION_LEVEL: u8 = 2;
const TYPE_INFO_LEVEL: u8 = 1;
const DEBUG_LEVEL: u8 = 1;

fn compiler() -> LuaCompiler {
    LuaCompiler::new()
        .set_optimization_level(OPTIMIZATION_LEVEL)
        .set_type_info_level(TYPE_INFO_LEVEL)
        .set_debug_level(DEBUG_LEVEL)
}

fn disabled() -> bool {
    std::env::var_os("SOL_NO_BYTECODE_CACHE").is_some_and(|value| {
        let value = value.to_string_lossy();
        let value = value.trim();
        !value.is_empty() && value != "0"
    })
}

fn cache_dir() -> Option<PathBuf> {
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

fn cache_key(path: &Path, source: &[u8]) -> String {
    let identity = path.to_string_lossy();
    let luau_version = mlua::ffi::luau_version().unwrap_or("unknown");
    let roblox_fflags = std::env::var("SOL_ROBLOX_FFLAGS").unwrap_or_default();

    let mut manifest = String::with_capacity(256 + identity.len());
    manifest.push_str(FORMAT);
    let _ = write!(
        manifest,
        "\0kind=require\0identity={identity}\0luau={luau_version}\0sol={}\0opt={OPTIMIZATION_LEVEL}\0typeinfo={TYPE_INFO_LEVEL}\0debug={DEBUG_LEVEL}\0fflags={roblox_fflags}\0source={}",
        env!("CARGO_PKG_VERSION"),
        sol_utils::fast_hash128_hex(source),
    );
    sol_utils::fast_hash128_hex(manifest.as_bytes())
}

fn read_cached(path: &Path) -> Option<Vec<u8>> {
    let data = fs::read(path).ok()?;
    let header_len = MAGIC.len() + HASH_HEX;
    let valid = data.len() > header_len
        && data.starts_with(&MAGIC[..])
        && sol_utils::fast_hash128_hex(&data[header_len..]).as_bytes() == &data[MAGIC.len()..header_len];
    if !valid {
        // Truncated / corrupt entry: drop it, the caller recompiles.
        let _ = fs::remove_file(path);
        return None;
    }
    Some(data[header_len..].to_vec())
}

fn write_cached(path: &Path, payload: &[u8]) {
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }

    let mut data = Vec::with_capacity(MAGIC.len() + HASH_HEX + payload.len());
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(sol_utils::fast_hash128_hex(payload).as_bytes());
    data.extend_from_slice(payload);

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("module");
    let temp = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
    ));
    if fs::write(&temp, &data).is_err() {
        let _ = fs::remove_file(&temp);
        return;
    }
    // Content-addressed, so an existing file already holds the same bytes.
    // If rename still fails (Windows refuses to replace a file another
    // process holds open), keep the existing entry and drop the temp file.
    if fs::rename(&temp, path).is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// Loads `source` through the cache when it is a big text chunk.
///
/// Returns `None` when caching does not apply (small chunk, binary input,
/// opt-out, no cache dir, unwritable cache, or the source does not compile) -
/// the caller then loads the source exactly as before.
pub(crate) fn load(lua: &Lua, chunk_name: &str, path: &Path, source: &[u8]) -> Option<LuaFunction> {
    if source.len() < MIN_BYTES || disabled() {
        return None;
    }
    // Only cache modules we compiled from source - never re-cache bytecode.
    if matches!(lua.load(source).mode(), mlua::chunk::ChunkMode::Binary) {
        return None;
    }

    let dir = cache_dir()?;
    let key = cache_key(path, source);
    let cached = dir.join(&key[..2]).join(format!("{key}.luac"));

    if let Some(bytecode) = read_cached(&cached) {
        match lua.load(bytecode.as_slice()).set_name(chunk_name).into_function() {
            Ok(function) => return Some(function),
            Err(_) => {
                // Header/digest passed but Luau refused it (e.g. bytecode
                // from an incompatible Luau build): drop and recompile.
                let _ = fs::remove_file(&cached);
            }
        }
    }

    let bytecode = compiler().compile(source).ok()?;
    write_cached(&cached, &bytecode);
    lua.load(bytecode.as_slice())
        .set_name(chunk_name)
        .into_function()
        .ok()
}
