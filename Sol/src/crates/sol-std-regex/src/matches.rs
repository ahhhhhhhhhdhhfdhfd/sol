use std::ops::Range;

use mlua::prelude::*;
use regex::Match;

/**
    A wrapper over the `regex::Match` struct that can be used from Lua.

    Keeps the [`LuaString`] the match was found in instead of a copy of its
    text: holding a match only bumps a reference count, it never duplicates
    the haystack.
*/
pub struct LuaMatch {
    text: LuaString,
    start: usize,
    end: usize,
}

impl LuaMatch {
    /**
        Create a new `LuaMatch` instance from a Lua string and a `regex::Match`.
    */
    pub fn new(text: LuaString, matched: Match) -> Self {
        Self {
            text,
            start: matched.start(),
            end: matched.end(),
        }
    }

    fn range(&self) -> Range<usize> {
        self.start..self.end
    }

    fn slice(&self) -> String {
        let bytes = self.text.as_bytes();
        // The match came from a `&str`, so the range is valid UTF-8.
        std::str::from_utf8(&bytes[self.range()])
            .expect("match ranges come from a UTF-8 haystack")
            .to_string()
    }
}

impl LuaUserData for LuaMatch {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        // NOTE: Strings are 0 based in Rust but 1 based in Luau, and end of range in Rust is exclusive
        fields.add_field_method_get("start", |_, this| Ok(this.start.saturating_add(1)));
        fields.add_field_method_get("finish", |_, this| Ok(this.end));
        fields.add_field_method_get("len", |_, this| Ok(this.range().len()));
        fields.add_field_method_get("text", |_, this| Ok(this.slice()));

        fields.add_meta_field(LuaMetaMethod::Type, "RegexMatch");
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(LuaMetaMethod::Len, |_, this, ()| Ok(this.range().len()));
        methods.add_meta_method(LuaMetaMethod::ToString, |_, this, ()| Ok(this.slice()));
    }
}
