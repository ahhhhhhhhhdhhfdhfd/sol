use std::{collections::HashMap, fmt};

#[cfg(feature = "mlua")]
use mlua::prelude::*;

use rbx_reflection::EnumDescriptor;

#[cfg(feature = "mlua")]
use crate::datatypes::{userdata_impl_eq, userdata_impl_to_string};

type DbEnum = &'static EnumDescriptor<'static>;

/**
    A wrapper for [`rbx_reflection::EnumDescriptor`] that
    also provides access to the class descriptor from lua.
*/
#[derive(Debug, Clone, Copy)]
pub struct DatabaseEnum(DbEnum);

impl DatabaseEnum {
    pub(crate) fn new(inner: DbEnum) -> Self {
        Self(inner)
    }

    /**
        Get the name of this enum.
    */
    #[must_use]
    pub fn get_name(&self) -> String {
        self.0.name.to_string()
    }

    /**
        Get all known members of this enum.

        Note that this is a direct map of name -> enum values,
        and does not actually use the `EnumItem` datatype itself.
    */
    #[must_use]
    pub fn get_items(&self) -> HashMap<String, u32> {
        // Canonical items: ApiDump names (DB legacy-stored names renamed)
        // plus overlay members missing from the bundled database.
        crate::datatypes::types::Enum::from(self.0)
            .canonical_items()
            .into_iter()
            .collect()
    }
}

#[cfg(feature = "mlua")]
impl LuaUserData for DatabaseEnum {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Name", |_, this| Ok(this.get_name()));
        fields.add_field_method_get("Items", |_, this| Ok(this.get_items()));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl PartialEq for DatabaseEnum {
    fn eq(&self, other: &Self) -> bool {
        self.0.name == other.0.name
    }
}

impl fmt::Display for DatabaseEnum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ReflectionDatabaseEnum({})", self.0.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reflection::Database;

    #[test]
    fn items_are_complete_and_canonical() {
        let db = rbx_reflection_database::get().unwrap();
        for desc in db.enums.values() {
            let items = DatabaseEnum::new(desc).get_items();
            let canonical = crate::datatypes::types::Enum::from(desc).canonical_items();
            assert_eq!(items.len(), canonical.len(), "{}", desc.name);
            for (name, value) in canonical {
                assert_eq!(items.get(&name), Some(&value), "{}.{name}", desc.name);
            }
        }
    }

    #[test]
    fn legacy_names_are_not_listed() {
        let material = Database::default()
            .get_enum("Material")
            .unwrap()
            .get_items();
        assert!(material.contains_key("Foil"));
        assert!(!material.contains_key("Aluminum"));
    }

    #[test]
    fn overlay_family_items_are_listed() {
        let ortho = Database::default().get_enum("OrthographicMode").unwrap();
        let items = ortho.get_items();
        assert_eq!(items.get("MaxAxis"), Some(&3));
        assert_eq!(items.len(), 4);
    }
}
