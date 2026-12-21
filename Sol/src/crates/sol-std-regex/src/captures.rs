use mlua::prelude::*;
use regex::{Captures, Regex};
use self_cell::self_cell;

use super::matches::LuaMatch;

type OptionalCaptures<'a> = Option<Captures<'a>>;

self_cell! {
    struct LuaCapturesInner {
        // Borrowed from the Lua string, which the owner keeps pinned in the
        // Lua state for as long as the captures live.
        owner: LuaBorrowedStr,
        #[covariant]
        dependent: OptionalCaptures,
    }
}

/**
    A wrapper over the `regex::Captures` struct that can be used from Lua.

    Keeps the searched text alive for as long as the captures are alive,
    and remembers the named groups of the pattern so they can be exposed
    as table keys without re-parsing the pattern.
*/
pub struct LuaCaptures {
    inner: LuaCapturesInner,
    text: LuaString,
    capture_names: Vec<String>,
}

impl LuaCaptures {
    /**
        Create a new `LuaCaptures` instance from a `Regex` pattern and a Lua string.

        Returns `Some(_)` if captures were found, `None` if no captures were found.
    */
    pub fn new(pattern: &Regex, text: LuaString) -> LuaResult<Option<Self>> {
        let capture_names = pattern
            .capture_names()
            .flatten()
            .map(ToString::to_string)
            .collect();
        let borrowed = text.to_str()?;
        let inner = LuaCapturesInner::new(borrowed, |owned| pattern.captures(owned));
        Ok(if inner.borrow_dependent().is_some() {
            Some(Self {
                inner,
                text,
                capture_names,
            })
        } else {
            None
        })
    }

    fn captures(&self) -> &Captures<'_> {
        self.inner
            .borrow_dependent()
            .as_ref()
            .expect("None captures should not be used")
    }

    fn num_captures(&self) -> usize {
        // NOTE: Here we exclude the match for the entire regex
        // pattern, only counting the named and numbered captures
        self.captures().len() - 1
    }

    fn text(&self) -> LuaString {
        self.text.clone()
    }
}

impl LuaUserData for LuaCaptures {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("get", |_, this, index: usize| {
            Ok(this
                .captures()
                .get(index)
                .map(|m| LuaMatch::new(this.text(), m)))
        });

        methods.add_method("group", |_, this, group: String| {
            Ok(this
                .captures()
                .name(&group)
                .map(|m| LuaMatch::new(this.text(), m)))
        });

        methods.add_method("toTable", |lua, this, ()| {
            let captures = this.captures();
            let text = this.text();
            // Index 0 and the named groups live in the hash part.
            let table =
                lua.create_table_with_capacity(captures.len(), this.capture_names.len() + 1)?;
            for (index, matched) in captures.iter().enumerate() {
                if let Some(matched) = matched {
                    table.raw_set(index, LuaMatch::new(text.clone(), matched))?;
                }
            }
            for name in &this.capture_names {
                if let Some(matched) = captures.name(name) {
                    table.raw_set(name.as_str(), LuaMatch::new(text.clone(), matched))?;
                }
            }
            Ok(table)
        });

        methods.add_method("format", |_, this, format: String| {
            let mut new = String::with_capacity(format.len());
            this.captures().expand(&format, &mut new);
            Ok(new)
        });

        methods.add_meta_method(LuaMetaMethod::Len, |_, this, ()| Ok(this.num_captures()));
        methods.add_meta_method(LuaMetaMethod::ToString, |_, this, ()| {
            Ok(format!("{}", this.num_captures()))
        });
    }

    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field(LuaMetaMethod::Type, "RegexCaptures");
    }
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    #[test]
    fn capture_names_are_collected_in_order() {
        let re = Regex::new(r"(?<year>\d{4})-(?<month>\d{2})").unwrap();
        let names = re
            .capture_names()
            .flatten()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["year", "month"]);
    }
}
