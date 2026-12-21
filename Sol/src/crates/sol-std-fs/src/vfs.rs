use mlua::prelude::*;

/// Named registry slot holding the currently mounted VFS table.
const VFS_REGISTRY_KEY: &str = "sol.fs.vfs";

/**
    Canonicalizes a Lua-side path for VFS lookups: both separators become
    `/`, `.` segments vanish, `..` pops a segment (or stays at the root of
    an absolute path), repeated separators collapse.
*/
pub fn normalize_lua_path(path: &str) -> String {
    let absolute = path.starts_with('/') || path.starts_with('\\');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(last) if *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/**
    Keys to try for a VFS read, in order: the path exactly as given, then
    its normalized form. Duplicates are dropped so a clean path is one
    lookup.
*/
pub fn vfs_key_candidates(requested: &str) -> Vec<String> {
    let normalized = normalize_lua_path(requested);
    if normalized == requested {
        vec![requested.to_string()]
    } else {
        vec![requested.to_string(), normalized]
    }
}

/**
    Mounts a table of `{ [path] = contents }` over read paths, replacing
    any previous mount. Passing `nil` unmounts.
*/
pub fn mount(lua: &Lua, table: Option<LuaTable>) -> LuaResult<()> {
    match table {
        Some(table) => lua.set_named_registry_value(VFS_REGISTRY_KEY, table),
        None => lua.set_named_registry_value(VFS_REGISTRY_KEY, LuaValue::Nil),
    }
}

/**
    Reads `path` through the mounted VFS when an entry matches, otherwise
    falls back to the real filesystem.

    A matching entry must be a string - anything else is an error rather
    than a silent fallback, so a broken mount is loud.
*/
pub fn read(lua: &Lua, path: &str) -> LuaResult<Vec<u8>> {
    if let Ok(table) = lua.named_registry_value::<LuaTable>(VFS_REGISTRY_KEY) {
        for key in vfs_key_candidates(path) {
            match table.get::<LuaValue>(key.as_str())? {
                LuaValue::Nil => {}
                LuaValue::String(contents) => return Ok(contents.as_bytes().to_vec()),
                other => {
                    return Err(LuaError::RuntimeError(format!(
                        "VFS entry '{key}' is {}, expected string",
                        other.type_name()
                    )));
                }
            }
        }
    }
    std::fs::read(path)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{e} (path '{path}')")))
        .into_lua_err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_absolute() {
        assert_eq!(normalize_lua_path("/a//b/./c"), "/a/b/c");
        assert_eq!(normalize_lua_path("/a/b/../c"), "/a/c");
        assert_eq!(normalize_lua_path("/../a"), "/a");
    }

    #[test]
    fn normalize_relative() {
        assert_eq!(normalize_lua_path("a/b/../c"), "a/c");
        assert_eq!(normalize_lua_path("../a"), "../a");
        assert_eq!(normalize_lua_path("./"), ".");
    }

    #[test]
    fn normalize_backslashes() {
        assert_eq!(normalize_lua_path("\\a\\b"), "/a/b");
        assert_eq!(normalize_lua_path("a\\b"), "a/b");
    }

    #[test]
    fn candidates_dedup_clean_path() {
        assert_eq!(vfs_key_candidates("/a.txt"), vec!["/a.txt".to_string()]);
    }

    #[test]
    fn candidates_exact_then_normalized() {
        assert_eq!(
            vfs_key_candidates("/a//b.txt"),
            vec!["/a//b.txt".to_string(), "/a/b.txt".to_string()]
        );
    }
}
