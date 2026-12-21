use std::fmt;

#[cfg(feature = "mlua")]
use mlua::prelude::*;

use rbx_reflection::ReflectionDatabase;

mod class;
mod enums;
mod property;
mod utils;

pub use class::DatabaseClass;
pub use enums::DatabaseEnum;
pub use property::DatabaseProperty;

#[cfg(feature = "mlua")]
use super::datatypes::{userdata_impl_eq, userdata_impl_to_string};

type Db = &'static ReflectionDatabase<'static>;

/**
    Picks the name a case-insensitive lookup should resolve to.

    An exact match always wins. Otherwise the lexicographically smallest
    case-insensitive match is chosen, so the result never depends on hash map
    iteration order.
*/
fn select_name<'a>(names: impl Iterator<Item = &'a str>, wanted: &str) -> Option<&'a str> {
    let lowered = wanted.to_lowercase();
    let mut best: Option<&'a str> = None;
    for name in names {
        if name == wanted {
            return Some(name);
        }
        if name.trim().to_lowercase() == lowered && best.is_none_or(|current| name < current) {
            best = Some(name);
        }
    }
    best
}

/**
    A wrapper for [`rbx_reflection::ReflectionDatabase`] that
    also provides access to the reflection database from lua.
*/
#[derive(Debug, Clone, Copy)]
pub struct Database(Db);

impl Database {
    /**
        Creates a new database struct, referencing the bundled reflection database.
    */
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /**
        Get the version string of the database.

        This will follow the format `x.y.z.w`, which most
        commonly looks something like `0.567.0.123456789`.
    */
    #[must_use]
    pub fn get_version(&self) -> String {
        let [x, y, z, w] = self.0.version;
        format!("{x}.{y}.{z}.{w}")
    }

    /**
        Retrieves a list of all currently known enum names.

        Names are sorted so the output is deterministic across runs.
    */
    #[must_use]
    pub fn get_enum_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.0.enums.keys().map(ToString::to_string).collect();
        // Families present in the real ApiDump but missing from the bundled
        // database (see overlay data in datatypes/types/enum.rs).
        for name in crate::datatypes::types::Enum::overlay_family_names() {
            if !self.0.enums.contains_key(name) {
                names.push(name.to_string());
            }
        }
        names.sort();
        names.dedup();
        names
    }

    /**
        Retrieves a list of all currently known class names.

        Names are sorted so the output is deterministic across runs.
    */
    #[must_use]
    pub fn get_class_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.0.classes.keys().map(ToString::to_string).collect();
        names.sort();
        names
    }

    /**
        Gets an enum with the exact given name, if one exists.
    */
    pub fn get_enum(&self, name: impl AsRef<str>) -> Option<DatabaseEnum> {
        let name = name.as_ref();
        if let Some(e) = self.0.enums.get(name) {
            return Some(DatabaseEnum::new(e));
        }
        crate::datatypes::types::Enum::overlay_descriptor(name).map(DatabaseEnum::new)
    }

    /**
        Gets a class with the exact given name, if one exists.
    */
    pub fn get_class(&self, name: impl AsRef<str>) -> Option<DatabaseClass> {
        let c = self.0.classes.get(name.as_ref())?;
        Some(DatabaseClass::new(c))
    }

    /**
        Finds an enum with the given name.

        This will use case-insensitive matching and ignore leading and trailing whitespace.
    */
    pub fn find_enum(&self, name: impl AsRef<str>) -> Option<DatabaseEnum> {
        let raw = name.as_ref().trim();
        let names = self
            .0
            .enums
            .keys()
            .copied()
            .chain(crate::datatypes::types::Enum::overlay_family_names());
        select_name(names, raw).and_then(|name| self.get_enum(name))
    }

    /**
        Finds a class with the given name.

        This will use case-insensitive matching and ignore leading and trailing whitespace.
    */
    pub fn find_class(&self, name: impl AsRef<str>) -> Option<DatabaseClass> {
        let raw = name.as_ref().trim();
        select_name(self.0.classes.keys().copied(), raw).and_then(|name| self.get_class(name))
    }
}

#[cfg(feature = "mlua")]
impl LuaUserData for Database {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Version", |_, this| Ok(this.get_version()));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
        methods.add_method("GetEnumNames", |_, this, (): ()| Ok(this.get_enum_names()));
        methods.add_method(
            "GetClassNames",
            |_, this, (): ()| Ok(this.get_class_names()),
        );
        methods.add_method("GetEnum", |_, this, name: String| Ok(this.get_enum(name)));
        methods.add_method("GetClass", |_, this, name: String| Ok(this.get_class(name)));
        methods.add_method("FindEnum", |_, this, name: String| Ok(this.find_enum(name)));
        methods.add_method("FindClass", |_, this, name: String| {
            Ok(this.find_class(name))
        });
    }
}

impl Default for Database {
    fn default() -> Self {
        Self(rbx_reflection_database::get().unwrap())
    }
}

impl PartialEq for Database {
    fn eq(&self, _other: &Self) -> bool {
        true // All database userdatas refer to the same underlying rbx-dom database
    }
}

impl fmt::Display for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ReflectionDatabase")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::default()
    }

    #[test]
    fn enum_names_resolve_both_ways() {
        let db = db();
        let names = db.get_enum_names();
        assert!(names.contains(&"Material".to_string()));
        // Overlay family, not in the bundled database.
        assert!(names.contains(&"OrthographicMode".to_string()));

        // Sorted and unique.
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(names, sorted);

        for name in names {
            let e = db
                .get_enum(&name)
                .unwrap_or_else(|| panic!("GetEnum({name}) returned nil"));
            assert_eq!(e.get_name(), name);
            let found = db
                .find_enum(format!("  {}  ", name.to_lowercase()))
                .unwrap_or_else(|| panic!("FindEnum({name}) returned nil"));
            assert_eq!(found.get_name(), name);
        }
    }

    #[test]
    fn enum_lookup_is_exact_but_find_ignores_case_and_space() {
        let db = db();
        assert!(db.get_enum("Material").is_some());
        assert!(db.get_enum("material").is_none());
        assert!(db.get_enum("Material ").is_none());
        assert!(db.find_enum(" material ").is_some());
        assert!(db.find_enum("orthographicmode").is_some());
        assert!(db.find_enum("not an enum").is_none());
    }

    #[test]
    fn enum_items_are_canonical_and_complete() {
        let db = db();
        let material = db.get_enum("Material").unwrap();
        let items = material.get_items();
        assert_eq!(items.get("Plastic"), Some(&256));

        // Legacy names are not listed, canonical names are.
        let domain = db.get_enum("DomainType").unwrap();
        let domain_items = domain.get_items();
        assert_eq!(domain_items.get("Experience"), Some(&1));
        assert!(!domain_items.contains_key("EXPERIENCE"));

        // Overlay members are listed too.
        let ortho = db.get_enum("OrthographicMode").unwrap();
        assert_eq!(ortho.get_items().get("MaxAxis"), Some(&3));
    }

    #[test]
    fn class_names_resolve_both_ways() {
        let db = db();
        let names = db.get_class_names();
        assert!(!names.is_empty());
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        sorted.dedup();
        assert_eq!(names, sorted, "class names must be unique");
        for name in names {
            assert!(db.get_class(&name).is_some(), "{name}");
            assert!(db.find_class(format!(" {} ", name.to_lowercase())).is_some(), "{name}");
        }
    }

    #[test]
    fn select_name_is_exact_then_deterministic() {
        let names = ["Beta", "beta", "Alpha", "alpha"];
        assert_eq!(select_name(names.into_iter(), "Alpha"), Some("Alpha"));
        assert_eq!(select_name(names.into_iter(), "alpha"), Some("alpha"));
        // Case-insensitive fallback is stable: the smallest matching name.
        assert_eq!(select_name(names.into_iter(), "ALPHA"), Some("Alpha"));
        assert_eq!(select_name(names.into_iter(), "BETA"), Some("Beta"));
        assert_eq!(select_name(names.into_iter(), "gamma"), None);
    }

    #[test]
    fn find_enum_prefers_exact_then_case_insensitive() {
        let db = db();
        assert_eq!(db.find_enum("Material").unwrap().get_name(), "Material");
        assert_eq!(db.find_enum("  material  ").unwrap().get_name(), "Material");
        assert_eq!(
            db.find_enum(" orthographicmode ").unwrap().get_name(),
            "OrthographicMode"
        );
        assert!(db.find_enum("not an enum").is_none());
        // GetEnum stays exact.
        assert!(db.get_enum("material").is_none());
        assert!(db.get_enum(" Material").is_none());
    }

    #[test]
    fn find_class_ignores_case_and_space_but_get_class_is_exact() {
        let db = db();
        assert_eq!(db.find_class("  part  ").unwrap().get_name(), "Part");
        assert!(db.get_class("part").is_none());
        assert!(db.get_class("Part ").is_none());
    }
}
