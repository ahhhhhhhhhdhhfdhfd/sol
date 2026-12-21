//! The `Library` userdata returned by `ffi.load`.

use std::{cell::RefCell, sync::Arc};

use libloading::Library;
use mlua::prelude::*;

use crate::{invoke::invoke, signature::Signature};

/// A loaded shared library, exposed to Lua as a `Library` userdata.
///
/// The platform handle lives in an `Arc` so functions returned by `get` keep
/// the library loaded even after `close` is called; the handle is released
/// when the last function is garbage collected.
pub struct LuaLibrary {
    path: String,
    library: RefCell<Option<Arc<Library>>>,
}

impl LuaLibrary {
    /// Loads a shared library from the given path.
    pub(crate) fn load(path: &str) -> LuaResult<Self> {
        // Loading a library runs its initializer code, which is exactly as
        // trusted as the rest of the FFI surface.
        let library = unsafe { Library::new(path) }.map_err(|err| {
            LuaError::RuntimeError(format!("failed to load shared library '{path}': {err}"))
        })?;
        Ok(Self {
            path: path.to_string(),
            library: RefCell::new(Some(Arc::new(library))),
        })
    }

    fn open(&self) -> LuaResult<Arc<Library>> {
        self.library.borrow().clone().ok_or_else(|| {
            LuaError::RuntimeError(format!("library '{}' is already closed", self.path))
        })
    }

    /// Resolves a symbol to its raw address, keeping the library handle alive
    /// for the duration of the lookup.
    fn lookup(&self, name: &str) -> LuaResult<usize> {
        let library = self.open()?;
        let symbol =
            unsafe { library.get::<unsafe extern "C" fn()>(name.as_bytes()) }.map_err(|err| {
                LuaError::RuntimeError(format!(
                    "symbol '{name}' not found in library '{}': {err}",
                    self.path
                ))
            })?;
        Ok(*symbol as usize)
    }
}

impl LuaUserData for LuaLibrary {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Resolves `name` and wraps it in a Lua function following
        // `signature`. Bad signatures are rejected here, before the symbol is
        // called.
        methods.add_method("get", |lua, this, (name, signature): (String, String)| {
            let signature = Signature::parse(&signature).map_err(LuaError::RuntimeError)?;
            let address = this.lookup(&name)?;
            let library = this.open()?;
            lua.create_function(move |lua, args: LuaMultiValue| {
                // Keeping the handle in the closure guarantees the code
                // stays mapped while this function can still be called.
                let _keep_alive = &library;
                invoke(lua, address, &signature, args)
            })
        });

        // Returns whether the library exports a symbol called `name`.
        methods.add_method("has", |_, this, name: String| {
            let library = this.open()?;
            let found = unsafe { library.get::<unsafe extern "C" fn()>(name.as_bytes()) }.is_ok();
            Ok(found)
        });

        // Releases the library handle. Idempotent: calling it again does
        // nothing. Functions obtained before closing stay callable until they
        // are garbage collected.
        methods.add_method("close", |_, this, ()| {
            this.library.borrow_mut().take();
            Ok(())
        });

        methods.add_meta_method(LuaMetaMethod::ToString, |_, this, ()| {
            Ok(format!("Library({})", this.path))
        });
    }

    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        // The path the library was loaded from.
        fields.add_field_method_get("path", |_, this| Ok(this.path.clone()));
        fields.add_meta_field(LuaMetaMethod::Type, "Library");
    }
}
