use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::UNIX_EPOCH,
};

use mlua::prelude::*;

/// Walk limits - a polling watcher must never hang on a deep or huge tree.
const MAX_DEPTH: usize = 64;
const MAX_ENTRIES: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Created,
    Modified,
    Deleted,
}

impl ChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryStamp {
    pub mtime_nanos: u128,
    pub size: u64,
    pub is_dir: bool,
}

pub type Snapshot = BTreeMap<PathBuf, EntryStamp>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub kind: ChangeKind,
}

impl IntoLua for Change {
    fn into_lua(self, lua: &Lua) -> LuaResult<LuaValue> {
        let tab = lua.create_table_with_capacity(0, 2)?;
        tab.set("path", self.path.to_string_lossy().into_owned())?;
        tab.set("kind", self.kind.as_str())?;
        Ok(LuaValue::Table(tab))
    }
}

/**
    Walks `root` and records mtime + size for every entry.

    Errors are per-entry and skipped - a file removed mid-walk is a normal
    event for a watcher, not a failure. A missing root yields an empty
    snapshot, which the diff reads as "everything was deleted".
*/
pub fn snapshot(root: &Path) -> Snapshot {
    let mut out = Snapshot::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((path, depth)) = stack.pop() {
        if out.len() >= MAX_ENTRIES {
            break;
        }
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let is_dir = meta.is_dir();
        out.insert(
            path.clone(),
            EntryStamp {
                mtime_nanos,
                size: meta.len(),
                is_dir,
            },
        );
        if is_dir && depth < MAX_DEPTH && let Ok(entries) = std::fs::read_dir(&path) {
            for entry in entries.flatten() {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    out
}

/**
    Diffs two snapshots into a deterministic change list.

    Created and modified entries come in path order, then deleted entries
    in path order. Timestamp or size change counts as modified - polling
    cannot see finer detail than that without OS notifications.
*/
pub fn diff(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    let mut changes = Vec::new();
    for (path, stamp) in new {
        match old.get(path) {
            None => changes.push(Change {
                path: path.clone(),
                kind: ChangeKind::Created,
            }),
            // Directory mtime moves whenever a child appears or vanishes;
            // the child itself is the change, so dirs only report existence.
            Some(previous) if !stamp.is_dir && previous != stamp => changes.push(Change {
                path: path.clone(),
                kind: ChangeKind::Modified,
            }),
            Some(_) => {}
        }
    }
    for path in old.keys() {
        if !new.contains_key(path) {
            changes.push(Change {
                path: path.clone(),
                kind: ChangeKind::Deleted,
            });
        }
    }
    changes
}

struct WatcherState {
    snapshot: Snapshot,
    pending: Vec<Change>,
    closed: bool,
}

/**
    Polling file watcher exposed to Lua as the object returned by `fs.watch`.

    There are no OS notifications here - every `:changed()` / `:poll()` call
    re-walks the tree and diffs mtime + size against the previous snapshot.
    Semantics:

    - The snapshot is taken at creation, so changes before the first poll
      still show up.
    - `:changed()` refreshes and returns whether anything is pending.
    - `:poll()` refreshes and drains the pending list.
    - `:close()` stops watching; later polls return nothing.
    - The optional callback fires on every refresh that found changes.
*/
pub struct Watcher {
    root: PathBuf,
    inner: Mutex<WatcherState>,
    callback: Mutex<Option<LuaRegistryKey>>,
}

fn lock<T>(mutex: &Mutex<T>) -> LuaResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| LuaError::RuntimeError("fs watcher state is poisoned".to_string()))
}

impl Watcher {
    fn refresh(&self, lua: &Lua) -> LuaResult<()> {
        let changes = {
            let mut state = lock(&self.inner)?;
            if state.closed {
                return Ok(());
            }
            let new = snapshot(&self.root);
            let changes = diff(&state.snapshot, &new);
            state.snapshot = new;
            if changes.is_empty() {
                return Ok(());
            }
            state.pending.extend(changes.iter().cloned());
            changes
        };
        self.fire(lua, &changes)
    }

    fn fire(&self, lua: &Lua, changes: &[Change]) -> LuaResult<()> {
        // Take the key out while calling so a callback that re-enters the
        // watcher cannot deadlock on this mutex.
        let key = lock(&self.callback)?.take();
        let Some(key) = key else {
            return Ok(());
        };
        let result = (|| -> LuaResult<()> {
            let func: LuaFunction = lua.registry_value(&key)?;
            let tab = lua.create_table_with_capacity(changes.len(), 0)?;
            for change in changes {
                tab.raw_push(change.clone())?;
            }
            func.call::<()>(tab)
        })();
        let closed = lock(&self.inner)?.closed;
        if !closed {
            *lock(&self.callback)? = Some(key);
        } else {
            lua.remove_registry_value(key)?;
        }
        result
    }

    fn changed(&self, lua: &Lua) -> LuaResult<bool> {
        self.refresh(lua)?;
        Ok(!lock(&self.inner)?.pending.is_empty())
    }

    fn poll(&self, lua: &Lua) -> LuaResult<Vec<Change>> {
        self.refresh(lua)?;
        let mut state = lock(&self.inner)?;
        Ok(std::mem::take(&mut state.pending))
    }

    fn close(&self, lua: &Lua) -> LuaResult<()> {
        {
            let mut state = lock(&self.inner)?;
            state.closed = true;
            state.pending.clear();
        }
        if let Some(key) = lock(&self.callback)?.take() {
            lua.remove_registry_value(key)?;
        }
        Ok(())
    }
}

impl LuaUserData for Watcher {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("changed", |lua, this, ()| this.changed(lua));
        methods.add_method("poll", |lua, this, ()| this.poll(lua));
        methods.add_method("close", |lua, this, ()| this.close(lua));
    }
}

pub fn create_watcher(
    lua: &Lua,
    path: String,
    callback: Option<LuaFunction>,
) -> LuaResult<LuaAnyUserData> {
    let root = std::path::absolute(&path).unwrap_or_else(|_| PathBuf::from(&path));
    let snapshot = snapshot(&root);
    let callback = match callback {
        Some(func) => Some(lua.create_registry_value(func)?),
        None => None,
    };
    lua.create_userdata(Watcher {
        root,
        inner: Mutex::new(WatcherState {
            snapshot,
            pending: Vec::new(),
            closed: false,
        }),
        callback: Mutex::new(callback),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(mtime: u128, size: u64) -> EntryStamp {
        EntryStamp {
            mtime_nanos: mtime,
            size,
            is_dir: false,
        }
    }

    fn dir_stamp(mtime: u128) -> EntryStamp {
        EntryStamp {
            mtime_nanos: mtime,
            size: 0,
            is_dir: true,
        }
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let unique = format!(
            "sol_fs_watch_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn diff_detects_all_three_kinds() {
        let mut old = Snapshot::new();
        old.insert(PathBuf::from("gone.txt"), stamp(1, 10));
        old.insert(PathBuf::from("same.txt"), stamp(1, 10));
        old.insert(PathBuf::from("touched.txt"), stamp(1, 10));

        let mut new = Snapshot::new();
        new.insert(PathBuf::from("fresh.txt"), stamp(1, 10));
        new.insert(PathBuf::from("same.txt"), stamp(1, 10));
        new.insert(PathBuf::from("touched.txt"), stamp(2, 10));

        let changes = diff(&old, &new);
        assert_eq!(
            changes,
            vec![
                Change {
                    path: PathBuf::from("fresh.txt"),
                    kind: ChangeKind::Created
                },
                Change {
                    path: PathBuf::from("touched.txt"),
                    kind: ChangeKind::Modified
                },
                Change {
                    path: PathBuf::from("gone.txt"),
                    kind: ChangeKind::Deleted
                },
            ]
        );
    }

    #[test]
    fn diff_size_change_is_modified() {
        let mut old = Snapshot::new();
        old.insert(PathBuf::from("a.txt"), stamp(1, 10));
        let mut new = Snapshot::new();
        new.insert(PathBuf::from("a.txt"), stamp(1, 11));
        assert_eq!(
            diff(&old, &new),
            vec![Change {
                path: PathBuf::from("a.txt"),
                kind: ChangeKind::Modified
            }]
        );
    }

    #[test]
    fn diff_no_change_is_empty() {
        let mut old = Snapshot::new();
        old.insert(PathBuf::from("a.txt"), stamp(1, 10));
        assert!(diff(&old, &old.clone()).is_empty());
    }

    #[test]
    fn diff_ignores_directory_mtime() {
        let mut old = Snapshot::new();
        old.insert(PathBuf::from("dir"), dir_stamp(1));
        let mut new = Snapshot::new();
        new.insert(PathBuf::from("dir"), dir_stamp(2));
        assert!(diff(&old, &new).is_empty());
    }

    #[test]
    fn diff_directory_created() {
        let old = Snapshot::new();
        let mut new = Snapshot::new();
        new.insert(PathBuf::from("dir"), dir_stamp(1));
        assert_eq!(
            diff(&old, &new),
            vec![Change {
                path: PathBuf::from("dir"),
                kind: ChangeKind::Created
            }]
        );
    }

    #[test]
    fn snapshot_sees_created_modified_deleted() {
        let dir = scratch_dir("walk");
        let file = dir.join("a.txt");
        std::fs::write(&file, b"one").unwrap();

        let first = snapshot(&dir);
        assert!(first.contains_key(&file));
        assert_eq!(first[&file].size, 3);

        std::fs::write(&file, b"two-two").unwrap();
        let second = snapshot(&dir);
        assert_eq!(second[&file].size, 6);
        assert_ne!(first[&file], second[&file]);

        std::fs::remove_file(&file).unwrap();
        let third = snapshot(&dir);
        assert!(!third.contains_key(&file));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshot_missing_root_is_empty() {
        let dir = scratch_dir("missing");
        let gone = dir.join("does_not_exist");
        assert!(snapshot(&gone).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshot_walks_nested_dirs() {
        let dir = scratch_dir("nested");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("deep.txt"), b"x").unwrap();
        let snap = snapshot(&dir);
        assert!(snap.contains_key(&dir.join("sub")));
        assert!(snap.contains_key(&dir.join("sub").join("deep.txt")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
