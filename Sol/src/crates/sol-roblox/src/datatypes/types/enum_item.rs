use core::fmt;

use mlua::prelude::*;
use rbx_dom_weak::types::EnumItem as DomEnumItem;

use super::r#enum::lua_key_to_string;
use super::{super::*, enum_to_lua, Enum};

/**
    An implementation of the [EnumItem](https://create.roblox.com/docs/reference/engine/datatypes/EnumItem) Roblox datatype.

    This implements all documented properties, methods & constructors of the `EnumItem` class as of November 2026.
*/
#[derive(Debug, Clone)]
pub struct EnumItem {
    pub(crate) parent: Enum,
    pub(crate) name: String,
    pub(crate) value: u32,
}

impl EnumItem {
    pub(crate) fn from_enum_and_name(parent: &Enum, name: impl AsRef<str>) -> Option<Self> {
        parent.item_by_name(name.as_ref())
    }

    pub(crate) fn from_enum_and_value(parent: &Enum, value: u32) -> Option<Self> {
        parent.item_by_value(value)
    }

    pub(crate) fn from_enum_name_and_name(
        enum_name: impl AsRef<str>,
        name: impl AsRef<str>,
    ) -> Option<Self> {
        let parent = Enum::from_name(enum_name)?;
        Self::from_enum_and_name(&parent, name)
    }

    pub(crate) fn from_enum_name_and_value(enum_name: impl AsRef<str>, value: u32) -> Option<Self> {
        let parent = Enum::from_name(enum_name)?;
        Self::from_enum_and_value(&parent, value)
    }
}

impl LuaUserData for EnumItem {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("Name", |_, this| Ok(this.name.clone()));
        fields.add_field_method_get("Value", |_, this| Ok(this.value));
        fields.add_field_method_get("EnumType", |lua, this| {
            enum_to_lua(lua, this.parent.clone())
        });
        // Roblox scripts and checks read the parent enum as `.Enum` as well
        // as the documented `.EnumType`; both return the identical interned
        // Enum userdata.
        fields.add_field_method_get("Enum", |lua, this| enum_to_lua(lua, this.parent.clone()));
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Index, |_, this, key: LuaValue| {
            Err::<LuaValue, LuaError>(LuaError::RuntimeError(format!(
                "{} is not a valid member of \"{}\"",
                lua_key_to_string(&key),
                this
            )))
        });
        methods.add_meta_method(
            LuaMetaMethod::NewIndex,
            |_, this, (key, _value): (LuaValue, LuaValue)| {
                Err::<LuaValue, LuaError>(LuaError::RuntimeError(format!(
                    "{} is not a valid member of \"{}\"",
                    lua_key_to_string(&key),
                    this
                )))
            },
        );
        methods.add_meta_method(LuaMetaMethod::Eq, userdata_impl_eq);
        methods.add_meta_method(LuaMetaMethod::ToString, userdata_impl_to_string);
    }
}

impl FromLua for EnumItem {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        if let LuaValue::UserData(ud) = value {
            Ok(ud.borrow::<EnumItem>()?.to_owned())
        } else {
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "EnumItem".to_string(),
                message: None,
            })
        }
    }
}

impl fmt::Display for EnumItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Roblox: tostring(EnumItem) is "Enum.<Family>.<Item>",
        // e.g. tostring(Enum.KeyCode.X) == "Enum.KeyCode.X".
        write!(f, "Enum.{}.{}", self.parent.desc.name, self.name)
    }
}

impl PartialEq for EnumItem {
    fn eq(&self, other: &Self) -> bool {
        self.parent == other.parent && self.value == other.value
    }
}

impl From<EnumItem> for DomEnumItem {
    fn from(v: EnumItem) -> Self {
        DomEnumItem {
            ty: v.parent.desc.name.to_string(),
            value: v.value,
        }
    }
}

impl From<DomEnumItem> for EnumItem {
    fn from(value: DomEnumItem) -> Self {
        EnumItem::from_enum_name_and_value(value.ty, value.value)
            .expect("cannot convert rbx_type::EnumItem with unknown type into EnumItem")
    }
}

/*
    Userdata interning

    Enum items are interned in the same way as instances, so that two reads
    of the same enum item give the *same* userdata - matching Roblox, and
    making enum items work correctly as table keys and with rawequal.
*/
const ENUM_ITEM_CACHE_KEY: &str = "__sol_roblox_enum_item_cache";

/**
    Converts an enum item into its canonical lua userdata, creating and caching
    it the first time and returning the same userdata on subsequent calls.

    # Errors

    Errors if creating the userdata or accessing the interning cache fails.
*/
pub(crate) fn enum_item_to_lua(lua: &Lua, item: EnumItem) -> LuaResult<LuaValue> {
    let cache = interning_cache(lua, ENUM_ITEM_CACHE_KEY)?;
    // Item names repeat across families (Enum.Material.Stone and
    // Enum.PartType.Stone are different items), so the intern key includes
    // the family. Indexed families pack (family id, value) into one exact
    // double, so the lookup does no string formatting or hashing.
    let key: LuaValue = match item.parent.intern_id() {
        Some(family_id) => ((u64::from(family_id) << 32) | u64::from(item.value)).into_lua(lua)?,
        None => format!("{}.{}", item.parent.desc.name, item.name).into_lua(lua)?,
    };
    if let Ok(LuaValue::UserData(existing)) = cache.get::<LuaValue>(key.clone()) {
        return Ok(LuaValue::UserData(existing));
    }
    let userdata = lua.create_userdata(item)?;
    cache.set(key, &userdata)?;
    Ok(LuaValue::UserData(userdata))
}

/**
    Resolves a numeric enum value to its interned userdata, creating it on
    first use.

    The intern key comes from the family id and value, so an item that is
    already interned is returned without constructing an `EnumItem` - the
    per-access name clone disappears from every name/numeric index,
    `FromName` and `FromValue` read.

    Returns `None` for families without a `FamilyIndex` or for values with no
    item; callers then take the item-based path (which reports the error).
*/
pub(crate) fn enum_value_to_lua(
    lua: &Lua,
    parent: &Enum,
    value: u32,
) -> LuaResult<Option<LuaValue>> {
    let Some(family_id) = parent.intern_id() else {
        return Ok(None);
    };
    let cache = interning_cache(lua, ENUM_ITEM_CACHE_KEY)?;
    let key: LuaValue = ((u64::from(family_id) << 32) | u64::from(value)).into_lua(lua)?;
    if let Ok(LuaValue::UserData(existing)) = cache.get::<LuaValue>(key.clone()) {
        return Ok(Some(LuaValue::UserData(existing)));
    }
    let Some(item) = parent.item_by_value(value) else {
        return Ok(None);
    };
    let userdata = lua.create_userdata(item)?;
    cache.set(key, &userdata)?;
    Ok(Some(LuaValue::UserData(userdata)))
}

/**
    Converts an optional enum item into lua, returning [`LuaValue::Nil`] for [`None`].

    # Errors

    Errors if creating the userdata or accessing the interning cache fails.
*/
pub(crate) fn opt_enum_item_to_lua(lua: &Lua, item: Option<EnumItem>) -> LuaResult<LuaValue> {
    match item {
        Some(item) => enum_item_to_lua(lua, item),
        None => Ok(LuaValue::Nil),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(family: &str, name: &str) -> EnumItem {
        EnumItem::from_enum_name_and_name(family, name)
            .unwrap_or_else(|| panic!("missing enum item {family}.{name}"))
    }

    #[test]
    fn display_is_the_full_enum_path() {
        assert_eq!(item("Material", "Neon").to_string(), "Enum.Material.Neon");
        // Legacy alias resolves to the canonical item, whose name is shown.
        assert_eq!(item("KeyCode", "Unknown").to_string(), "Enum.KeyCode.None");
    }

    #[test]
    fn equality_is_family_and_value() {
        assert_eq!(item("Material", "Plastic"), item("Material", "Plastic"));
        assert_ne!(item("Material", "Plastic"), item("Material", "Neon"));
        // Same name and value under a different family is a different item.
        let a = item("Material", "Plastic");
        let b = EnumItem {
            parent: Enum::from_name("PartType").unwrap(),
            name: a.name.clone(),
            value: a.value,
        };
        assert_ne!(a, b);
    }

    #[test]
    fn equality_holds_across_access_paths() {
        for (family, name) in [("Material", "Neon"), ("KeyCode", "Unknown"), ("Font", "Gotham")] {
            let by_name = item(family, name);
            let by_value = EnumItem::from_enum_name_and_value(family, by_name.value).unwrap();
            assert_eq!(by_name, by_value);
            assert_eq!(
                by_name.to_string(),
                format!("Enum.{}.{}", family, by_name.name)
            );
        }
    }

    #[test]
    fn name_and_value_lookups_agree() {
        let by_name = item("Material", "Plastic");
        let by_value = EnumItem::from_enum_name_and_value("Material", by_name.value).unwrap();
        assert_eq!(by_name, by_value);
        assert_eq!(by_name.name, by_value.name);
    }

    #[test]
    fn unknown_family_or_item_is_none() {
        assert!(EnumItem::from_enum_name_and_name("NotAFamily", "X").is_none());
        assert!(EnumItem::from_enum_name_and_name("Material", "NotAnItem").is_none());
        assert!(EnumItem::from_enum_name_and_value("Material", u32::MAX).is_none());
    }

    #[test]
    fn dom_roundtrip_keeps_family_and_value() {
        let original = item("KeyCode", "A");
        let dom = DomEnumItem::from(original.clone());
        assert_eq!(dom.ty, "KeyCode");
        assert_eq!(dom.value, original.value);
        let back = EnumItem::from(dom);
        assert_eq!(back, original);
        assert_eq!(back.name, "A");
    }
}
