#![allow(clippy::cargo_common_metadata)]

use std::io::ErrorKind as IoErrorKind;
use std::path::{Path, PathBuf};

use async_fs as fs;
use bstr::BString;
use mlua::prelude::*;

use sol_utils::TableBuilder;

mod copy;
mod metadata;
mod options;
mod path_utils;
mod read;
mod vfs;
mod watch;

use self::copy::copy;
use self::metadata::FsMetadata;
use self::options::{FsReadOptions, FsWriteOptions};

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/**
    Returns a string containing type definitions for the `fs` standard library.
*/
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/**
    Creates the `fs` standard library module.

    # Errors

    Errors when out of memory.
*/
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    TableBuilder::new(lua)?
        .with_async_function("readFile", fs_read_file)?
        .with_async_function("readDir", fs_read_dir)?
        .with_async_function("writeFile", fs_write_file)?
        .with_async_function("writeDir", fs_write_dir)?
        .with_async_function("removeFile", fs_remove_file)?
        .with_async_function("removeDir", fs_remove_dir)?
        .with_async_function("metadata", fs_metadata)?
        // mkdir/stat-style aliases: the same implementations under the
        // names Node/Python-style guests reach for.
        .with_async_function("stat", fs_metadata)?
        .with_async_function("mkdir", fs_write_dir)?
        .with_async_function("rmdir", fs_remove_dir)?
        .with_async_function("unlink", fs_remove_file)?
        .with_async_function("rename", fs_move)?
        .with_async_function("exists", fs_exists)?
        .with_async_function("realpath", fs_realpath)?
        .with_function("tempdir", fs_tempdir)?
        .with_async_function("isFile", fs_is_file)?
        .with_async_function("isDir", fs_is_dir)?
        .with_async_function("move", fs_move)?
        .with_async_function("copy", fs_copy)?
        .with_function("read_mmap", fs_read_mmap)?
        .with_function("read_lines", fs_read_lines)?
        .with_function("watch", fs_watch)?
        .with_function("mount_vfs", fs_mount_vfs)?
        .with_function("vfs_read", fs_vfs_read)?
        .with_function("join", fs_join)?
        .with_function("normalize", fs_normalize)?
        .with_function("absolute", fs_absolute)?
        .with_function("relative", fs_relative)?
        .with_function("extname", fs_extname)?
        .with_function("basename", fs_basename)?
        .with_function("dirname", fs_dirname)?
        .build_readonly()
}

async fn fs_exists(_: Lua, path: String) -> LuaResult<bool> {
    Ok(fs::metadata(path).await.is_ok())
}

async fn fs_realpath(_: Lua, path: String) -> LuaResult<String> {
    let display = path.clone();
    let p = fs::canonicalize(path)
        .await
        .map_err(|e| LuaError::RuntimeError(format!("Failed to resolve path '{display}': {e}")))?;
    Ok(p.to_string_lossy().into_owned())
}

fn fs_tempdir(_: &Lua, (): ()) -> LuaResult<String> {
    Ok(std::env::temp_dir().to_string_lossy().into_owned())
}

async fn fs_read_file(lua: Lua, path: String) -> LuaResult<LuaString> {
    // Same core as read_mmap: one open, one metadata-sized allocation, one
    // read loop - but off the main thread, since this is the async API.
    let display = path.clone();
    let bytes = blocking::unblock(move || read::read_buffered(path))
        .await
        .map_err(|e| LuaError::RuntimeError(format!("Failed to read file '{display}': {e}")))?;

    lua.create_string(bytes)
}

async fn fs_read_dir(_: Lua, path: String) -> LuaResult<Vec<String>> {
    // One blocking round trip for the whole listing. Reading entries through
    // the async ReadDir stream dispatches to the blocking pool once per
    // entry - 1 + N round trips for a directory with N entries.
    let display = path.clone();
    blocking::unblock(move || -> std::io::Result<Vec<String>> {
        let mut dir_strings = Vec::new();
        for dir_entry in std::fs::read_dir(&path)? {
            let dir_entry = dir_entry?;
            match dir_entry.file_name().to_str() {
                Some(dir_name_str) => dir_strings.push(dir_name_str.to_owned()),
                None => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!(
                            "File name could not be converted into a string: '{}'",
                            dir_entry.file_name().to_string_lossy()
                        ),
                    ));
                }
            }
        }
        Ok(dir_strings)
    })
    .await
    .map_err(|e| LuaError::RuntimeError(format!("Failed to read directory '{display}': {e}")))
}

async fn fs_write_file(_: Lua, (path, contents): (String, BString)) -> LuaResult<()> {
    // `async_fs::write` clones the whole payload before dispatching it to a
    // blocking thread; moving it into `std::fs::write` writes the same file
    // with the same errors and one copy less.
    let display = path.clone();
    blocking::unblock(move || -> std::io::Result<()> {
        match std::fs::write(&path, &contents[..]) {
            Err(e) if e.kind() == IoErrorKind::NotFound => {
                // "os error 3" alone gives no clue which of the path's
                // components is missing; name the parent that does not exist.
                match Path::new(&path).parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => {
                        Err(std::io::Error::new(
                            e.kind(),
                            format!("parent directory '{}' does not exist ({e})", parent.display()),
                        ))
                    }
                    _ => Err(e),
                }
            }
            other => other,
        }
    })
    .await
    .map_err(|e| LuaError::RuntimeError(format!("Failed to write file '{display}': {e}")))
}

async fn fs_write_dir(_: Lua, path: String) -> LuaResult<()> {
    let display = path.clone();
    fs::create_dir_all(&path)
        .await
        .map_err(|e| LuaError::RuntimeError(format!("Failed to create directory '{display}': {e}")))
}

async fn fs_remove_file(_: Lua, path: String) -> LuaResult<()> {
    let display = path.clone();
    fs::remove_file(&path)
        .await
        .map_err(|e| LuaError::RuntimeError(format!("Failed to remove file '{display}': {e}")))
}

async fn fs_remove_dir(_: Lua, path: String) -> LuaResult<()> {
    let display = path.clone();
    fs::remove_dir_all(&path)
        .await
        .map_err(|e| LuaError::RuntimeError(format!("Failed to remove directory '{display}': {e}")))
}

async fn fs_metadata(_: Lua, path: String) -> LuaResult<FsMetadata> {
    match fs::metadata(&path).await {
        Err(e) if e.kind() == IoErrorKind::NotFound => Ok(FsMetadata::not_found()),
        Ok(meta) => Ok(FsMetadata::from(meta)),
        Err(e) => Err(LuaError::RuntimeError(format!(
            "Failed to read metadata for '{path}': {e}"
        ))),
    }
}

async fn fs_is_file(_: Lua, path: String) -> LuaResult<bool> {
    match fs::metadata(&path).await {
        Err(e) if e.kind() == IoErrorKind::NotFound => Ok(false),
        Ok(meta) => Ok(meta.is_file()),
        Err(e) => Err(LuaError::RuntimeError(format!(
            "Failed to read metadata for '{path}': {e}"
        ))),
    }
}

async fn fs_is_dir(_: Lua, path: String) -> LuaResult<bool> {
    match fs::metadata(&path).await {
        Err(e) if e.kind() == IoErrorKind::NotFound => Ok(false),
        Ok(meta) => Ok(meta.is_dir()),
        Err(e) => Err(LuaError::RuntimeError(format!(
            "Failed to read metadata for '{path}': {e}"
        ))),
    }
}

async fn fs_move(_: Lua, (from, to, options): (String, String, FsWriteOptions)) -> LuaResult<()> {
    let path_from = PathBuf::from(from);
    // Async metadata instead of Path::exists, which blocks the event loop
    // on a synchronous syscall (twice).
    if fs::metadata(&path_from).await.is_err() {
        return Err(LuaError::RuntimeError(format!(
            "No file or directory exists at the path '{}'",
            path_from.display()
        )));
    }
    let path_to = PathBuf::from(to);
    if !options.overwrite && fs::metadata(&path_to).await.is_ok() {
        return Err(LuaError::RuntimeError(format!(
            "A file or directory already exists at the path '{}'",
            path_to.display()
        )));
    }
    fs::rename(&path_from, &path_to).await.map_err(|e| {
        LuaError::RuntimeError(format!(
            "Failed to move '{}' to '{}': {e}",
            path_from.display(),
            path_to.display()
        ))
    })?;
    Ok(())
}

async fn fs_copy(_: Lua, (from, to, options): (String, String, FsWriteOptions)) -> LuaResult<()> {
    copy(from, to, options).await
}

/**
    Buffered fast-path read, the memory-map shape without the map:
    one open, one allocation sized from the file metadata, one read loop.
    Shares its read core with `readFile` - the difference is only that this
    one is blocking (it runs on the calling thread, no async dispatch).

    Returns a string by default; pass `true` or `{ as = "buffer" }` to get
    a Luau buffer instead. Blocking - it runs on the calling thread.
*/
fn fs_read_mmap(lua: &Lua, (path, options): (String, FsReadOptions)) -> LuaResult<LuaValue> {
    let bytes = read::read_buffered(&path)
        .map_err(|e| LuaError::RuntimeError(format!("Failed to read file '{path}': {e}")))?;
    if options.as_buffer {
        Ok(LuaValue::Buffer(lua.create_buffer(bytes)?))
    } else {
        Ok(LuaValue::String(lua.create_string(bytes)?))
    }
}

/**
    Reads a file once and returns an iterator that yields its lines,
    `\n`-split with trailing `\r` stripped, without the final newline's
    empty line. Usable directly in a generic `for`.

    The whole file is buffered up front; this is an ergonomic helper, not
    a streaming reader for files larger than memory.
*/
fn fs_read_lines(lua: &Lua, path: String) -> LuaResult<LuaFunction> {
    let bytes = read::read_buffered(&path)
        .map_err(|e| LuaError::RuntimeError(format!("Failed to read file '{path}': {e}")))?;
    let lines = read::split_lines(&bytes)
        .into_iter()
        .map(|line| lua.create_string(line))
        .collect::<LuaResult<Vec<_>>>()?;
    drop(bytes);
    let iter = std::sync::Mutex::new(lines.into_iter());
    lua.create_function(move |_, ()| {
        let next = iter
            .lock()
            .map_err(|_| LuaError::RuntimeError("fs.read_lines iterator is poisoned".to_string()))?
            .next();
        Ok(next)
    })
}

/**
    Creates a polling watcher for a file or directory tree.

    No OS notifications - each `:changed()` / `:poll()` re-walks the tree and
    diffs mtime + size against the previous snapshot. Returns an object with
    `:changed() -> boolean`, `:poll() -> {{ path, kind }}` (kind is
    `created`, `modified` or `deleted`) and `:close()`. The optional callback
    fires with the change list on every poll that found changes.
*/
fn fs_watch(
    lua: &Lua,
    (path, callback): (String, Option<LuaFunction>),
) -> LuaResult<LuaAnyUserData> {
    watch::create_watcher(lua, path, callback)
}

/**
    Mounts a `{ [path] = contents }` table over read paths. Passing `nil`
    unmounts. See `fs.vfs_read`.
*/
fn fs_mount_vfs(lua: &Lua, table: Option<LuaTable>) -> LuaResult<()> {
    vfs::mount(lua, table)
}

/**
    Reads a path through the mounted VFS when an entry matches (exact key
    first, then the normalized key), falling back to the real filesystem.
    Blocking.
*/
fn fs_vfs_read(lua: &Lua, path: String) -> LuaResult<LuaString> {
    let bytes = vfs::read(lua, &path)?;
    lua.create_string(bytes)
}

/**
    Joins path segments with the platform separator. Purely string-based -
    a later absolute segment does not reset the result.
*/
fn fs_join(lua: &Lua, parts: LuaMultiValue) -> LuaResult<String> {
    let mut owned = Vec::new();
    for part in parts {
        owned.push(String::from_lua(part, lua)?);
    }
    Ok(path_utils::join(&owned))
}

/**
    Lexically normalizes a path - resolves `.` and `..`, collapses
    separators, keeps the root. No filesystem access.
*/
fn fs_normalize(_: &Lua, path: String) -> LuaResult<String> {
    Ok(path_utils::normalize(&path))
}

/**
    Makes a path absolute against the working directory. Does not resolve
    symlinks and does not require the path to exist.
*/
fn fs_absolute(_: &Lua, path: String) -> LuaResult<String> {
    path_utils::absolute(&path).into_lua_err()
}

/**
    Computes the lexical relative path from one path to another.
*/
fn fs_relative(_: &Lua, (from, to): (String, String)) -> LuaResult<String> {
    Ok(path_utils::relative(&from, &to))
}

/**
    Extension of the final component, including the dot, or `""`.
*/
fn fs_extname(_: &Lua, path: String) -> LuaResult<String> {
    Ok(path_utils::extname(&path))
}

/**
    Final component of a path - the file or directory name.
*/
fn fs_basename(_: &Lua, path: String) -> LuaResult<String> {
    Ok(path_utils::basename(&path))
}

/**
    Parent directory of a path, or `.` when there is none.
*/
fn fs_dirname(_: &Lua, path: String) -> LuaResult<String> {
    Ok(path_utils::dirname(&path))
}
