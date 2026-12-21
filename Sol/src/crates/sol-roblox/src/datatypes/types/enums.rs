use core::fmt;

use mlua::prelude::*;

use super::r#enum::{family_is_excluded, lua_key_to_string, OVERLAY_FAMILIES};
use super::{super::*, enum_to_lua, Enum};

/**
    An implementation of the [Enums](https://create.roblox.com/docs/reference/engine/datatypes/Enums) Roblox datatype.

    This implements all documented properties, methods & constructors of the Enums class as of November 2026.
*/
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Enums;

impl Enums {
    /// Every exposed enum family, sorted by name.
    ///
    /// The reference exports (enums.json and ApiDump.json) define the set:
    /// families only the exports have are added from the overlay data in
    /// `enum.rs`, and database families neither export has are filtered out.
    pub(crate) fn families() -> Vec<Enum> {
        exposed_family_descriptors()
            .iter()
            .map(|desc| Enum::from(*desc))
            .collect()
    }
}

/// The exposed family descriptors in name order, resolved once.
///
/// `GetEnums` used to rebuild, filter and sort the whole family list on every
/// call; the set is fixed after startup, so it is computed once.
fn exposed_family_descriptors() -> &'static [&'static rbx_reflection::EnumDescriptor<'static>] {
    static CACHE: std::sync::OnceLock<Vec<&'static rbx_reflection::EnumDescriptor<'static>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let db = rbx_reflection_database::get().unwrap();
        let mut all: Vec<&'static rbx_reflection::EnumDescriptor<'static>> =
            db.enums.values().collect();
        for &(name, _) in OVERLAY_FAMILIES {
            if !db.enums.contains_key(name)
                && let Some(desc) = Enum::overlay_descriptor(name)
            {
                all.push(desc);
            }
        }
        all.retain(|desc| !family_is_excluded(desc.name));
        // Sorted so the listing is deterministic across runs.
        all.sort_by_key(|desc| desc.name);
        all
    })
}

impl LuaUserData for Enums {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        // Methods
        methods.add_method("GetEnums", |lua, _, ()| {
            Self::families()
                .into_iter()
                .map(|e| enum_to_lua(lua, e))
                .collect::<LuaResult<Vec<_>>>()
        });
        methods.add_meta_method(LuaMetaMethod::Index, |lua, _, key: LuaValue| {
            // Valid UTF-8 string keys resolve without allocating; anything
            // else goes through the shared key formatter.
            let family = match &key {
                LuaValue::String(s) => match s.to_str() {
                    Ok(name) => Enum::from_name(&*name),
                    Err(_) => Enum::from_name(s.to_string_lossy()),
                },
                _ => Enum::from_name(lua_key_to_string(&key)),
            };
            match family {
                Some(e) => enum_to_lua(lua, e),
                None => Err::<LuaValue, LuaError>(LuaError::RuntimeError(format!(
                    "{} is not a valid member of \"Enum\"",
                    lua_key_to_string(&key),
                ))),
            }
        });
        methods.add_meta_method(
            LuaMetaMethod::NewIndex,
            |_, _, (key, _value): (LuaValue, LuaValue)| {
                Err::<LuaValue, LuaError>(LuaError::RuntimeError(format!(
                    "{} is not a valid member of \"Enum\"",
                    lua_key_to_string(&key)
                )))
            },
        );
        // Metamethods
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl fmt::Display for Enums {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Enum")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_are_sorted_unique_and_match_the_reference_exports() {
        let families = Enums::families();
        let names: Vec<&str> = families.iter().map(|e| e.desc.name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(names, sorted, "families are not sorted and unique");
        assert!(names.contains(&"FileMode"), "enums.json-only family missing");
        assert!(names.contains(&"TagReplicability"), "ApiDump-only family missing");
        assert!(!names.contains(&"AnimatedImagePlaybackState"), "database-only family exposed");
        assert!(!names.contains(&"ProjectServiceOperationResult"), "database-only family exposed");
    }
}
