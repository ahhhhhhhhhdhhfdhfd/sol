use core::fmt;
use std::collections::HashMap;

#[cfg(feature = "mlua")]
use mlua::prelude::*;

use rbx_dom_weak::types::Variant as DomVariant;
use rbx_reflection::ClassDescriptor;

#[cfg(feature = "mlua")]
use rbx_reflection::DataType;

use super::{property::DatabaseProperty, utils::*};

#[cfg(feature = "mlua")]
use crate::datatypes::{
    conversion::DomValueToLua,
    types::{enum_item_to_lua, EnumItem},
    userdata_impl_eq, userdata_impl_to_string,
};

type DbClass = &'static ClassDescriptor<'static>;

/**
    A wrapper for [`rbx_reflection::ClassDescriptor`] that
    also provides access to the class descriptor from lua.
*/
#[derive(Debug, Clone, Copy)]
pub struct DatabaseClass(DbClass);

impl DatabaseClass {
    pub(crate) fn new(inner: DbClass) -> Self {
        Self(inner)
    }

    /**
        Get the name of this class.
    */
    #[must_use]
    pub fn get_name(&self) -> String {
        self.0.name.to_string()
    }

    /**
        Get the superclass (parent class) of this class.

        May be `None` if no parent class exists.
    */
    #[must_use]
    pub fn get_superclass(&self) -> Option<String> {
        let sup = self.0.superclass.as_ref()?;
        Some(sup.to_string())
    }

    /**
        Get all known properties for this class.
    */
    #[must_use]
    pub fn get_properties(&self) -> HashMap<String, DatabaseProperty> {
        self.0
            .properties
            .iter()
            .map(|(name, prop)| (name.to_string(), DatabaseProperty::new(self.0, prop)))
            .collect()
    }

    /**
        Get all default values for properties of this class.
    */
    #[must_use]
    pub fn get_defaults(&self) -> HashMap<String, DomVariant> {
        self.0
            .default_properties
            .iter()
            .map(|(name, prop)| (name.to_string(), prop.clone()))
            .collect()
    }

    /**
        Get all tags describing the class.

        These include information such as if the class can be replicated
        to players at runtime, and top-level class categories.
    */
    pub fn get_tags_str(&self) -> Vec<&'static str> {
        self.0
            .tags
            .iter()
            .copied()
            .map(class_tag_to_str)
            .collect::<Vec<_>>()
    }
}

#[cfg(feature = "mlua")]
impl LuaUserData for DatabaseClass {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Name", |_, this| Ok(this.get_name()));
        fields.add_field_method_get("Superclass", |_, this| Ok(this.get_superclass()));
        fields.add_field_method_get("Properties", |_, this| Ok(this.get_properties()));
        fields.add_field_method_get("DefaultProperties", |lua, this| {
            let defaults = this.get_defaults();
            let mut map = HashMap::with_capacity(defaults.len());
            for (name, prop) in defaults {
                if let DomVariant::Enum(enum_value) = prop {
                    // Enum defaults must resolve: a silently-missing entry
                    // hides database bugs, so a failure is an error.
                    let item = make_enum_value(this.0, &name, enum_value.to_u32())?;
                    map.insert(name, enum_item_to_lua(lua, item)?);
                } else if let Ok(value) = LuaValue::dom_value_to_lua(lua, &prop) {
                    map.insert(name, value);
                }
                // Anything else has no Lua representation (Tags, Attributes,
                // SecurityCapabilities, ...) - there is nothing to hand out.
            }
            Ok(map)
        });
        fields.add_field_method_get("Tags", |_, this| Ok(this.get_tags_str()));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl PartialEq for DatabaseClass {
    fn eq(&self, other: &Self) -> bool {
        self.0.name == other.0.name
    }
}

impl fmt::Display for DatabaseClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ReflectionDatabaseClass({})", self.0.name)
    }
}

#[cfg(all(test, feature = "mlua"))]
mod tests {
    use super::*;

    fn class(name: &str) -> DbClass {
        rbx_reflection_database::get()
            .unwrap()
            .classes
            .get(name)
            .unwrap_or_else(|| panic!("missing class {name}"))
    }

    #[test]
    fn enum_descriptor_walks_the_superclass_chain() {
        // Declared on BasePart, defaulted on Part.
        assert_eq!(
            find_enum_name(class("Part"), "Material").as_deref(),
            Some("Material")
        );
        assert_eq!(
            find_enum_name(class("Part"), "TopSurface").as_deref(),
            Some("SurfaceType")
        );
    }

    #[test]
    fn non_enum_and_unknown_properties_have_no_enum_descriptor() {
        assert_eq!(find_enum_name(class("Part"), "Anchored"), None);
        assert_eq!(find_enum_name(class("Part"), "NotAProperty"), None);
    }

    #[test]
    fn enum_default_errors_name_the_property_and_family() {
        let missing_descriptor = make_enum_value(class("Part"), "Anchored", 0).unwrap_err();
        assert!(
            missing_descriptor
                .to_string()
                .contains("Failed to get default property 'Anchored' - No enum descriptor was found"),
            "{missing_descriptor}"
        );

        let missing_value = make_enum_value(class("Part"), "Material", u32::MAX).unwrap_err();
        assert!(
            missing_value.to_string().contains(
                "Failed to get default property 'Material' - Enum.Material does not contain numeric value 4294967295"
            ),
            "{missing_value}"
        );
    }
}

#[cfg(feature = "mlua")]
fn find_enum_name(inner: DbClass, name: impl AsRef<str>) -> Option<String> {
    let name = name.as_ref();
    let db = rbx_reflection_database::get().unwrap();
    // Default properties are flattened over the whole hierarchy, but the
    // property descriptor that carries the enum type may live on any
    // superclass (Part.Shape is declared on BasePart, for example), so the
    // nearest descriptor wins just like normal property lookup.
    let mut current = Some(inner);
    while let Some(class) = current {
        if let Some(prop_info) = class.properties.get(name) {
            return match &prop_info.data_type {
                DataType::Enum(enum_name) => Some(enum_name.to_string()),
                _ => None,
            };
        }
        current = class
            .superclass
            .and_then(|superclass| db.classes.get(superclass));
    }
    None
}

#[cfg(feature = "mlua")]
fn make_enum_value(inner: DbClass, name: impl AsRef<str>, value: u32) -> LuaResult<EnumItem> {
    let name = name.as_ref();
    let enum_name = find_enum_name(inner, name).ok_or_else(|| {
        LuaError::RuntimeError(format!(
            "Failed to get default property '{name}' - No enum descriptor was found",
        ))
    })?;
    EnumItem::from_enum_name_and_value(&enum_name, value).ok_or_else(|| {
        LuaError::RuntimeError(format!(
            "Failed to get default property '{name}' - Enum.{enum_name} does not contain numeric value {value}",
        ))
    })
}
