use mlua::prelude::*;

/// The `__type` / `__tostring` metavalues of a table or userdata, fetched
/// with a single metatable lookup.
#[derive(Default)]
pub struct TypeMetavalues {
    pub typename: Option<String>,
    pub tostringed: Option<String>,
}

pub fn get_table_metavalues(tab: &LuaTable) -> TypeMetavalues {
    let Some(meta) = tab.metatable() else {
        return TypeMetavalues::default();
    };
    let typename = meta
        .get::<LuaString>(LuaMetaMethod::Type.name())
        .ok()
        .and_then(|s| s.to_str().ok().map(|s| s.to_string()));
    let tostringed = match meta.get::<LuaValue>(LuaMetaMethod::ToString.name()) {
        Ok(LuaValue::String(s)) => Some(s.to_string_lossy()),
        Ok(LuaValue::Function(f)) => f.call(tab.clone()).ok(),
        _ => None,
    };
    TypeMetavalues {
        typename,
        tostringed,
    }
}

pub fn get_userdata_metavalues(usr: &LuaAnyUserData) -> TypeMetavalues {
    let Ok(meta) = usr.metatable() else {
        return TypeMetavalues::default();
    };
    let typename = meta
        .get::<LuaString>(LuaMetaMethod::Type.name())
        .ok()
        .and_then(|s| s.to_str().ok().map(|s| s.to_string()));
    let tostringed = match meta.get::<LuaValue>(LuaMetaMethod::ToString.name()) {
        Ok(LuaValue::String(s)) => Some(s.to_string_lossy()),
        Ok(LuaValue::Function(f)) => f.call(usr.clone()).ok(),
        _ => None,
    };
    TypeMetavalues {
        typename,
        tostringed,
    }
}
