use std::{
    collections::HashMap,
    fs::read as read_file,
    io::Result as IoResult,
    path::{Path, PathBuf},
};

use sol_utils::path::{
    LuauFilePath, LuauModulePath, clean_path_and_make_absolute,
    constants::{FILE_CHUNK_PREFIX, FILE_NAME_CONFIG},
    relative_path_normalize, relative_path_parent,
};
use mlua::prelude::*;

use super::loader::RequireLoader;

/// Upper bound for the resolution memo, after which it is cleared. A long
/// REPL session may require thousands of distinct paths; the memo must not
/// grow without bound, and re-resolving after a clear is just the old cost.
const RESOLVED_CACHE_LIMIT: usize = 4096;

#[derive(Debug)]
pub(crate) struct RequireResolver {
    /// Path to the current module, absolute.
    ///
    /// Not guaranteed to be a valid filesystem
    /// path, and should not be used as such.
    absolute: PathBuf,
    /// Path to the current module, relative.
    ///
    /// Not guaranteed to be a valid filesystem
    /// path, and should not be used as such.
    relative: PathBuf,
    /// Path to the current filesystem entry that
    /// directly represents the current module path.
    resolved: Option<LuauModulePath>,
    /// Memo of successful resolutions, keyed by the absolute path.
    ///
    /// Resolution only depends on the absolute path, and the require-by-string
    /// algorithm revisits the same directory chain on every `require` call
    /// (it re-navigates from the calling chunk's directory each time). Without
    /// the memo every call repeats every filesystem stat for the whole chain;
    /// measured at ~0.8 ms per cached require on Windows. Entries are only
    /// added for successful resolutions, so a path that appears later on disk
    /// still resolves normally.
    resolved_cache: HashMap<PathBuf, LuauModulePath>,
    /// Loader and accompanying state.
    loader: RequireLoader,
}

impl RequireResolver {
    pub(crate) fn new() -> Self {
        Self {
            relative: PathBuf::new(),
            absolute: PathBuf::new(),
            resolved: None,
            resolved_cache: HashMap::new(),
            loader: RequireLoader::new(),
        }
    }

    fn navigate_reset(&mut self) {
        self.relative = PathBuf::new();
        self.absolute = PathBuf::new();
        self.resolved = None;
    }

    fn navigate_to(
        &mut self,
        relative: PathBuf,
        absolute: PathBuf,
    ) -> Result<(), LuaNavigateError> {
        // Avoid unnecessary filesystem calls when possible - ResolvedPath
        // should always point to the same filesystem entry as long as the
        // relative and absolute module paths stay the same.
        if self.relative == relative && self.absolute == absolute {
            return Ok(());
        }

        // Same entry as a previous require visited: reuse its resolution
        // instead of repeating the stat storm (up to nine probes per step).
        if let Some(resolved) = self.resolved_cache.get(&absolute) {
            self.resolved = Some(resolved.clone());
            self.absolute = absolute;
            self.relative = relative;
            return Ok(());
        }

        // Make sure to resolve path **before** updating any paths state
        let resolved = LuauModulePath::resolve(&absolute)?;

        if self.resolved_cache.len() >= RESOLVED_CACHE_LIMIT {
            self.resolved_cache.clear();
        }
        self.resolved_cache
            .insert(absolute.clone(), resolved.clone());

        self.absolute = absolute;
        self.relative = relative;
        self.resolved = Some(resolved);

        Ok(())
    }
}

impl LuaRequire for RequireResolver {
    fn is_require_allowed(&self, chunk_name: &str) -> bool {
        chunk_name.starts_with(FILE_CHUNK_PREFIX)
    }

    fn reset(&mut self, chunk_name: &str) -> Result<(), LuaNavigateError> {
        // NOTE: This is not actually necessary, but makes our resolver state
        // behave a bit more consistently - it ensures `resolved == None` when
        // no file has been resolved from the current module path navigation.
        // It is really only useful when debugging the require resolver state.
        self.navigate_reset();

        if let Some(path) = chunk_name.strip_prefix(FILE_CHUNK_PREFIX) {
            let rel = relative_path_normalize(Path::new(path));
            let abs = clean_path_and_make_absolute(&rel);

            self.navigate_to(rel, abs)
        } else {
            Err(LuaNavigateError::Other(LuaError::runtime(
                "cannot reset require state from non-file chunk",
            )))
        }
    }

    fn jump_to_alias(&mut self, path: &str) -> Result<(), LuaNavigateError> {
        let rel = relative_path_normalize(Path::new(path));
        let abs = clean_path_and_make_absolute(&rel);

        self.navigate_to(rel, abs)
    }

    fn to_parent(&mut self) -> Result<(), LuaNavigateError> {
        let mut rel = self.relative.clone();
        let mut abs = self.absolute.clone();

        if abs.pop() {
            relative_path_parent(&mut rel);
            self.navigate_to(rel, abs)
        } else {
            /*
                We have reached the root and can not navigate further up.

                Require-by-string has some special behavior here - for path aliases,
                including the special "@self" alias to work, we must return exactly
                `NotFound`, not success or any other kind of error.

                This is due to how rbs traverses parents, when searching for a
                config file that may have aliases in it.

                When `NotFound` is returned, rbs will call `reset` if the alias
                was "@self", or, error mentioning that no alias config was found.
            */
            Err(LuaNavigateError::NotFound)
        }
    }

    fn to_child(&mut self, name: &str) -> Result<(), LuaNavigateError> {
        let rel = self.relative.join(name);
        let abs = self.absolute.join(name);

        self.navigate_to(rel, abs)
    }

    fn has_module(&self) -> bool {
        // `navigate_to` already resolved this path, and `resolve` only
        // returns `File` after an `is_file` succeeded - do not stat the
        // same path a second time.
        matches!(
            self.resolved.as_ref().map(LuauModulePath::target),
            Some(LuauFilePath::File(_))
        )
    }

    fn cache_key(&self) -> String {
        let resolved = self.resolved.as_ref();
        resolved.expect("called has_module first").to_string()
    }

    fn has_config(&self) -> bool {
        // Same idea: a resolved `Directory` already proved the directory
        // exists, and a resolved `File` means it is not a directory.
        match self.resolved.as_ref().map(LuauModulePath::target) {
            Some(LuauFilePath::Directory(_)) => self.absolute.join(FILE_NAME_CONFIG).is_file(),
            Some(LuauFilePath::File(_)) => false,
            None => self.absolute.is_dir() && self.absolute.join(FILE_NAME_CONFIG).is_file(),
        }
    }

    fn config(&self) -> IoResult<Vec<u8>> {
        read_file(self.absolute.join(FILE_NAME_CONFIG))
    }

    fn loader(&self, lua: &Lua) -> LuaResult<LuaFunction> {
        let resolved = self.resolved.as_ref();
        let resolved = resolved.expect("called has_module first");
        let resolved = resolved.target().as_file().expect("tried to require a dir");
        self.loader.load(lua, self.relative.as_path(), resolved)
    }
}
