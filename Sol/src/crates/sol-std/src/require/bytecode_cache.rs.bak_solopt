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
const FORMAT: &str = "sol-bytecode-1";
const MAGIC: &[u8; 8] = b"SOLBC001";

// Must match the guest compiler configured in `Runtime::new`; they are part
// of the key, so changing them invalidates old entries.
const OPTIMIZATION_LEVEL: u8 = 2;
const TYPE_INFO_LEVEL: u8 = 1;
const DEBUG_LEVEL: u8 = 1;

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

// Same FIPS 180-4 implementation as the `sol` CLI's sha256 module - neither
// crate has a hashing dependency to share.
fn sha256_hex(data: &[u8]) -> String {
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
        sha256_hex(source),
    );
    sha256_hex(manifest.as_bytes())
}

fn read_cached(path: &Path) -> Option<Vec<u8>> {
    let data = fs::read(path).ok()?;
    let header_len = MAGIC.len() + 64;
    let valid = data.len() > header_len
        && data.starts_with(&MAGIC[..])
        && sha256_hex(&data[header_len..]).as_bytes() == &data[MAGIC.len()..header_len];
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

    let mut data = Vec::with_capacity(MAGIC.len() + 64 + payload.len());
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(sha256_hex(payload).as_bytes());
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
