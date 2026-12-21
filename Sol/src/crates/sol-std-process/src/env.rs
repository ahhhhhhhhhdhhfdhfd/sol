use std::{
    collections::{BTreeMap, HashMap},
    ffi::{OsStr, OsString},
    sync::{Arc, Mutex},
};

use async_process::Command;
use mlua::prelude::*;
use os_str_bytes::{OsStrBytes, OsStringBytes};

use sol_utils::process::ProcessEnv;

/**
    Creates the `process.env` table.

    The table is a live view of the environment snapshot the runtime
    captured from the parent process, not a detached copy:

    * `env.NAME` reads a variable, `env.NAME = value` sets it, and
      `env.NAME = nil` removes it
    * iteration yields variables in lexicographic (byte) key order,
      because the backing store is a sorted map - do not rely on the
      order matching the parent process
    * `env.get(name)`, `env.set(name, value)`, `env.unset(name)` and
      `env.snapshot()` are also available, unless a variable with that
      exact name exists (real variables shadow the helpers)

    Writes update the shared snapshot used by this runtime. Child
    processes spawned through `process.exec` / `process.create` inherit
    the OS environment with those writes replayed on top.
*/
///
/// # Errors
///
/// Errors when the proxy table or its metamethods cannot be created.
pub fn create_env_table(lua: &Lua, env: ProcessEnv, edits: EnvEdits) -> LuaResult<LuaTable> {
    let handle = EnvHandle {
        env,
        edits,
        cache: Arc::new(Mutex::new(EnvCache::default())),
    };

    let table = lua.create_table()?;
    let meta = lua.create_table()?;
    let helpers = lua.create_table()?;

    let get_handle = handle.clone();
    let get = lua.create_function(move |lua, key: LuaValue| {
        Ok(get_handle.get(lua, &key)?.unwrap_or(LuaValue::Nil))
    })?;

    let set_handle = handle.clone();
    let set = lua.create_function(move |_, (key, value): (LuaValue, LuaValue)| {
        EnvHandle::set(&set_handle, &key, &value)
    })?;

    let unset_handle = handle.clone();
    let unset =
        lua.create_function(move |_, key: LuaValue| EnvHandle::unset(&unset_handle, &key))?;

    let snapshot_handle = handle.clone();
    let snapshot =
        lua.create_function(move |lua, (): ()| EnvHandle::snapshot(&snapshot_handle, lua))?;

    helpers.set("get", get)?;
    helpers.set("set", set.clone())?;
    helpers.set("unset", unset)?;
    helpers.set("snapshot", snapshot)?;

    // Reads: real variables first, then the helper names.
    let index_handle = handle.clone();
    let index_helpers = helpers.clone();
    meta.set(
        "__index",
        lua.create_function(move |lua, (_this, key): (LuaTable, LuaValue)| {
            if let Some(value) = index_handle.get(lua, &key)? {
                return Ok(value);
            }
            match &key {
                LuaValue::String(string) => match string.to_str() {
                    Ok(name) => index_helpers.raw_get(&*name),
                    Err(_) => Ok(LuaValue::Nil),
                },
                LuaValue::Buffer(buffer) => {
                    let bytes = buffer.to_vec();
                    match std::str::from_utf8(&bytes) {
                        Ok(name) => index_helpers.raw_get(name),
                        Err(_) => Ok(LuaValue::Nil),
                    }
                }
                _ => Ok(LuaValue::Nil),
            }
        })?,
    )?;

    // Writes: every key is absent from the proxy table, so every
    // assignment lands here. Metamethods receive the table itself as the
    // first argument, unlike the `env.set(key, value)` helper.
    let newindex_handle = handle.clone();
    meta.set(
        "__newindex",
        lua.create_function(
            move |_, (_this, key, value): (LuaTable, LuaValue, LuaValue)| {
                newindex_handle.set(&key, &value)
            },
        )?,
    )?;

    let len_handle = handle.clone();
    meta.set(
        "__len",
        lua.create_function(move |_, _: LuaTable| Ok(len_handle.env.len()))?,
    )?;

    let iter_handle = handle;
    let iter = lua.create_function(move |lua, _: LuaTable| {
        let mut entries = iter_handle.env.get_all_bytes().into_iter();
        lua.create_function_mut(move |lua, (): ()| match entries.next() {
            Some((key, value)) => Ok((
                LuaValue::String(lua.create_string(key)?),
                LuaValue::String(lua.create_string(value)?),
            )),
            None => Ok((LuaValue::Nil, LuaValue::Nil)),
        })
    })?;
    meta.set("__iter", iter.clone())?;
    meta.set("__pairs", iter)?;

    table.set_metatable(Some(meta))?;

    Ok(table)
}

/**
    Edits made through `process.env`, kept as a delta from the startup
    snapshot.

    Child processes inherit the OS environment, so only the variables that
    changed are replayed onto their command - spawning after an edit stays
    O(changed) instead of clearing and rebuilding the whole environment
    block.
*/
#[derive(Debug, Clone, Default)]
pub struct EnvEdits {
    changes: Arc<Mutex<BTreeMap<OsString, Option<OsString>>>>,
}

impl EnvEdits {
    /// Records the final state of one variable, `None` meaning removed.
    fn record(&self, key: &[u8], value: Option<&[u8]>) {
        let Some(key) = OsString::from_io_vec(key.to_vec()) else {
            return;
        };
        if !is_valid_key(&key) {
            return;
        }
        let value = match value {
            Some(value) => {
                let Some(value) = OsString::from_io_vec(value.to_vec()) else {
                    return;
                };
                if !is_valid_value(&value) {
                    return;
                }
                Some(value)
            }
            None => None,
        };
        self.changes.lock().unwrap().insert(key, value);
    }

    /// Replays the edits onto a child command. Variables set explicitly in
    /// the spawn options are applied after this and still win.
    pub fn apply(&self, cmd: &mut Command) {
        if self.is_empty() {
            return;
        }
        let changes = self.changes.lock().unwrap();
        for (key, value) in changes.iter() {
            match value {
                Some(value) => cmd.env(key, value),
                None => cmd.env_remove(key),
            };
        }
    }

    fn is_empty(&self) -> bool {
        self.changes.lock().unwrap().is_empty()
    }
}

// `ProcessEnv` silently drops invalid pairs; the delta must drop exactly
// the same ones or a child would get a variable the proxy never had.
fn is_valid_key(key: &OsStr) -> bool {
    key.to_io_bytes()
        .is_some_and(|bytes| !bytes.is_empty() && !bytes.contains(&b'=') && !bytes.contains(&b'\0'))
}

fn is_valid_value(value: &OsStr) -> bool {
    value.to_io_bytes().is_some_and(|bytes| !bytes.contains(&b'\0'))
}

/// Memoized reads of the proxy. Any write clears it, so a lookup can never
/// see a stale value.
#[derive(Default)]
struct EnvCache {
    values: HashMap<Box<[u8]>, Option<LuaString>>,
}

#[derive(Clone)]
struct EnvHandle {
    env: ProcessEnv,
    edits: EnvEdits,
    cache: Arc<Mutex<EnvCache>>,
}

impl EnvHandle {
    /// Reads one variable, memoizing the result. `None` means the variable
    /// does not exist.
    fn get(&self, lua: &Lua, key: &LuaValue) -> LuaResult<Option<LuaValue>> {
        match with_bytes(key, "key", |key| self.get_bytes(lua, key))? {
            Some(value) => value,
            None => Ok(None),
        }
    }

    fn get_bytes(&self, lua: &Lua, key: &[u8]) -> LuaResult<Option<LuaValue>> {
        {
            let cache = self.cache.lock().unwrap();
            if let Some(cached) = cache.values.get(key) {
                return Ok(cached.clone().map(LuaValue::String));
            }
        }
        let value = match self.env.get_value_bytes(key) {
            Some(value) => Some(lua.create_string(&value)?),
            None => None,
        };
        self.cache
            .lock()
            .unwrap()
            .values
            .insert(key.into(), value.clone());
        Ok(value.map(LuaValue::String))
    }

    fn set(&self, key: &LuaValue, value: &LuaValue) -> LuaResult<()> {
        let key = with_bytes(key, "key", <[u8]>::to_vec)?.ok_or_else(|| {
            LuaError::runtime("Environment variable key must be a string or buffer")
        })?;
        let value = with_bytes(value, "value", <[u8]>::to_vec)?;
        match &value {
            Some(value) => self.env.set_value_bytes(key.as_slice(), value.clone()),
            None => self.env.remove_value_bytes(key.as_slice()),
        }
        self.edits.record(&key, value.as_deref());
        self.cache.lock().unwrap().values.clear();
        Ok(())
    }

    fn unset(&self, key: &LuaValue) -> LuaResult<()> {
        let key = with_bytes(key, "key", <[u8]>::to_vec)?.ok_or_else(|| {
            LuaError::runtime("Environment variable key must be a string or buffer")
        })?;
        self.env.remove_value_bytes(key.as_slice());
        self.edits.record(&key, None);
        self.cache.lock().unwrap().values.clear();
        Ok(())
    }

    fn snapshot(&self, lua: &Lua) -> LuaResult<LuaTable> {
        let all = self.env.get_all_bytes();
        let table = lua.create_table_with_capacity(0, all.len())?;
        for (key, value) in all {
            table.raw_set(lua.create_string(key)?, lua.create_string(value)?)?;
        }
        Ok(table)
    }
}

/// Runs `f` on the bytes of a string or buffer value, without copying a
/// Lua string. `Ok(None)` for nil; buffers are copied out because mlua does
/// not expose a borrowed buffer slice.
fn with_bytes<R>(value: &LuaValue, what: &str, f: impl FnOnce(&[u8]) -> R) -> LuaResult<Option<R>> {
    match value {
        LuaValue::Nil => Ok(None),
        LuaValue::String(string) => Ok(Some(f(&string.as_bytes()))),
        LuaValue::Buffer(buffer) => {
            let bytes = buffer.to_vec();
            Ok(Some(f(&bytes)))
        }
        other => Err(LuaError::runtime(format!(
            "Expected environment variable {what} to be a string or buffer, got '{}'",
            other.type_name()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use mlua::prelude::*;

    use sol_utils::process::ProcessEnv;

    use super::{EnvEdits, create_env_table};

    #[test]
    fn proxy_reads_writes_and_removes() -> LuaResult<()> {
        let lua = Lua::new();
        let env = ProcessEnv::empty();
        let edits = EnvEdits::default();
        let table = create_env_table(&lua, env, edits.clone())?;

        table.set("FOO", "bar")?;
        assert_eq!(table.get::<String>("FOO")?, "bar");
        assert!(!edits.is_empty());

        table.set("FOO", LuaValue::Nil)?;
        assert!(table.get::<Option<String>>("FOO")?.is_none());

        table.set("FOO", "bar")?;
        table.get::<LuaFunction>("unset")?.call::<()>("FOO")?;
        assert!(table.get::<Option<String>>("FOO")?.is_none());

        Ok(())
    }

    #[test]
    fn proxy_iterates_in_sorted_order() -> LuaResult<()> {
        let lua = Lua::new();
        let env = ProcessEnv::empty();
        let table = create_env_table(&lua, env, EnvEdits::default())?;
        table.set("B", "2")?;
        table.set("A", "1")?;
        table.set("C", "3")?;

        lua.globals().set("env", table)?;
        let ordered: String = lua
            .load(
                r#"
                local parts = {}
                for key, value in env do
                    parts[#parts + 1] = key .. "=" .. value
                end
                return table.concat(parts, ",")
                "#,
            )
            .eval()?;
        assert_eq!(ordered, "A=1,B=2,C=3");

        Ok(())
    }

    #[test]
    fn snapshot_is_a_detached_copy() -> LuaResult<()> {
        let lua = Lua::new();
        let env = ProcessEnv::empty();
        let table = create_env_table(&lua, env, EnvEdits::default())?;
        table.set("KEY", "value")?;

        let snapshot = table.get::<LuaFunction>("snapshot")?.call::<LuaTable>(())?;
        assert_eq!(snapshot.get::<String>("KEY")?, "value");

        snapshot.set("KEY", "changed")?;
        assert_eq!(table.get::<String>("KEY")?, "value");

        Ok(())
    }
}
