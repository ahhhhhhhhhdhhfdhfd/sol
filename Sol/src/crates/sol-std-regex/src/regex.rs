use std::sync::Arc;

use mlua::prelude::*;
use regex::{Captures, Regex, RegexBuilder};

use super::{captures::LuaCaptures, matches::LuaMatch};

/**
    A wrapper over the `regex::Regex` struct that can be used from Lua.

    The compiled pattern is stored behind an [`Arc`], so cloning a
    `LuaRegex` (which happens every time the userdata is passed around)
    only bumps a reference count and never recompiles the pattern. A
    single pattern is compiled exactly once in [`LuaRegex::new`] /
    [`LuaRegex::with_options`] and every clone shares that program.
*/
#[derive(Debug, Clone)]
pub struct LuaRegex {
    inner: Arc<Regex>,
}

impl LuaRegex {
    /**
        Create a new `LuaRegex` instance from a `String` pattern.

        # Errors

        Errors when the pattern is not a valid regular expression.
    */
    pub fn new(pattern: String) -> LuaResult<Self> {
        Regex::new(&pattern)
            .map(|inner| Self {
                inner: Arc::new(inner),
            })
            .map_err(LuaError::external)
    }

    /**
        Create a new `LuaRegex` from a pattern and an optional table of
        flags. Recognised keys are `caseInsensitive`, `multiLine` and
        `dotAll`; anything else is ignored, and a missing key keeps the
        `regex` crate default.

        # Errors

        Errors when the pattern is not a valid regular expression, or
        when a flag value is not a boolean.
    */
    pub fn with_options(pattern: String, options: Option<LuaTable>) -> LuaResult<Self> {
        let Some(options) = options else {
            return Self::new(pattern);
        };
        let mut builder = RegexBuilder::new(&pattern);
        if let Some(value) = options.get::<Option<bool>>("caseInsensitive")? {
            builder.case_insensitive(value);
        }
        if let Some(value) = options.get::<Option<bool>>("multiLine")? {
            builder.multi_line(value);
        }
        if let Some(value) = options.get::<Option<bool>>("dotAll")? {
            builder.dot_matches_new_line(value);
        }
        builder
            .build()
            .map(|inner| Self {
                inner: Arc::new(inner),
            })
            .map_err(LuaError::external)
    }

    /**
        Returns the compiled pattern, shared with every clone.
    */
    fn regex(&self) -> &Regex {
        &self.inner
    }
}

impl LuaUserData for LuaRegex {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("isMatch", |_, this, text: LuaString| {
            let text = text.to_str()?;
            Ok(this.regex().is_match(&text))
        });

        methods.add_method("find", |_, this, text: LuaString| {
            let haystack = text.to_str()?;
            Ok(this
                .regex()
                .find(&haystack)
                .map(|m| LuaMatch::new(text, m)))
        });

        methods.add_method("findIter", |_, this, text: LuaString| {
            let haystack = text.to_str()?;
            Ok(this
                .regex()
                .find_iter(&haystack)
                .map(|m| LuaMatch::new(text.clone(), m))
                .collect::<Vec<_>>())
        });

        methods.add_method("captures", |_, this, text: LuaString| {
            LuaCaptures::new(this.regex(), text)
        });

        methods.add_method("collectMatches", |lua, this, text: LuaString| {
            let haystack = text.to_str()?;
            let names = this
                .regex()
                .capture_names()
                .flatten()
                .collect::<Vec<_>>();
            let mut collected = Vec::new();
            for captures in this.regex().captures_iter(&haystack) {
                let entry = lua.create_table_with_capacity(0, 2)?;
                if let Some(full) = captures.get(0) {
                    entry.raw_set("match", LuaMatch::new(text.clone(), full))?;
                }
                // Index 0 and the named groups live in the hash part.
                let groups = lua.create_table_with_capacity(captures.len(), names.len() + 1)?;
                for (index, matched) in captures.iter().enumerate() {
                    if let Some(matched) = matched {
                        groups.raw_set(index, LuaMatch::new(text.clone(), matched))?;
                    }
                }
                for name in &names {
                    if let Some(matched) = captures.name(name) {
                        groups.raw_set(*name, LuaMatch::new(text.clone(), matched))?;
                    }
                }
                entry.raw_set("captures", groups)?;
                collected.push(entry);
            }
            Ok(collected)
        });

        methods.add_method("captureNames", |lua, this, ()| {
            let count = this.regex().capture_names().flatten().count();
            let names = lua.create_table_with_capacity(count, 0)?;
            for (index, name) in this.regex().capture_names().flatten().enumerate() {
                names.raw_set(index + 1, name)?;
            }
            Ok(names)
        });

        methods.add_method("split", |_, this, text: LuaString| {
            let haystack = text.to_str()?;
            Ok(this
                .regex()
                .split(&haystack)
                .map(ToString::to_string)
                .collect::<Vec<_>>())
        });

        // TODO: Determine whether it's desirable and / or feasible to support
        // using a function or table for `replace` like in the lua string library
        methods.add_method(
            "replace",
            |_, this, (haystack, replacer): (LuaString, LuaString)| {
                let haystack = haystack.to_str()?;
                let replacer = replacer.to_str()?;
                Ok(this.regex().replace(&haystack, &*replacer).to_string())
            },
        );

        methods.add_method(
            "replaceAll",
            |lua, this, (haystack, replacer): (LuaString, LuaValue)| {
                let haystack = haystack.to_str()?;
                match replacer {
                    LuaValue::String(replacer) => {
                        let replacer = replacer.to_str()?;
                        Ok(this.regex().replace_all(&haystack, &*replacer).to_string())
                    }
                    LuaValue::Function(callback) => {
                        replace_all_with_callback(lua, this.regex(), &haystack, &callback)
                    }
                    other => Err(LuaError::runtime(format!(
                        "replaceAll replacer must be a string or a function, got {}",
                        other.type_name()
                    ))),
                }
            },
        );

        methods.add_meta_method(LuaMetaMethod::ToString, |_, this, ()| {
            Ok(this.regex().as_str().to_string())
        });
    }

    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field(LuaMetaMethod::Type, "Regex");
    }
}

/**
    Replaces every match with the result of calling a Lua callback.

    The callback receives the full match text and a table of capture
    groups, keyed by both their index and their name. Returning `nil`
    keeps the original text for that match.
*/
fn replace_all_with_callback(
    lua: &Lua,
    regex: &Regex,
    haystack: &str,
    callback: &LuaFunction,
) -> LuaResult<String> {
    let mut output = String::with_capacity(haystack.len());
    let mut last_end = 0;
    let named = regex.capture_names().flatten().count();
    for captures in regex.captures_iter(haystack) {
        let Some(full) = captures.get(0) else {
            continue;
        };
        output.push_str(&haystack[last_end..full.start()]);
        let groups = capture_table(lua, regex, &captures, named)?;
        let replacement = callback.call::<LuaValue>((full.as_str(), groups))?;
        match replacement {
            LuaValue::Nil => output.push_str(full.as_str()),
            LuaValue::String(replacement) => match replacement.to_str() {
                // The common case: valid UTF-8, borrowed from the Lua string.
                Ok(replacement) => output.push_str(&replacement),
                // Keep the old lossy behaviour for non-UTF-8 results.
                Err(_) => output.push_str(&replacement.to_string_lossy()),
            },
            other => {
                return Err(LuaError::runtime(format!(
                    "replaceAll callback must return a string or nil, got {}",
                    other.type_name()
                )));
            }
        }
        last_end = full.end();
    }
    output.push_str(&haystack[last_end..]);
    Ok(output)
}

fn capture_table<'t>(
    lua: &Lua,
    regex: &Regex,
    captures: &Captures<'t>,
    named: usize,
) -> LuaResult<LuaTable> {
    // Both parts are known up front: no rehashing while filling the table.
    // Index 0 lives in the hash part, hence the +1.
    let groups = lua.create_table_with_capacity(captures.len(), named + 1)?;
    for (index, matched) in captures.iter().enumerate() {
        if let Some(matched) = matched {
            groups.raw_set(index, matched.as_str())?;
        }
    }
    for name in regex.capture_names().flatten() {
        if let Some(matched) = captures.name(name) {
            groups.raw_set(name, matched.as_str())?;
        }
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::{LuaRegex, replace_all_with_callback};
    use mlua::prelude::*;
    use regex::Regex;
    use std::sync::Arc;

    fn regex(pattern: &str) -> LuaRegex {
        LuaRegex::new(pattern.to_string()).expect("pattern should compile")
    }

    #[test]
    fn compiled_program_is_shared_between_clones() {
        let original = regex(r"(?<word>\w+)");
        let clone = original.clone();
        assert!(Arc::ptr_eq(&original.inner, &clone.inner));
    }

    #[test]
    fn flags_configure_the_pattern() {
        let lua = Lua::new();
        let options = lua.create_table().unwrap();
        options.set("caseInsensitive", true).unwrap();
        options.set("multiLine", true).unwrap();
        options.set("dotAll", true).unwrap();
        let re = LuaRegex::with_options("^a.b$".to_string(), Some(options)).unwrap();
        assert!(re.regex().is_match("A\nB"));
    }

    #[test]
    fn flag_defaults_keep_regex_crate_behaviour() {
        let re = regex("abc");
        assert!(!re.regex().is_match("ABC"));
        let re = regex("^b");
        assert!(!re.regex().is_match("a\nb"));
        let re = regex("a.b");
        assert!(!re.regex().is_match("a\nb"));
    }

    #[test]
    fn named_capture_groups_are_supported() {
        let re = Regex::new(r"(?<year>\d{4})-(?<month>\d{2})-(?<day>\d{2})")
            .expect("pattern should compile");
        let captures = re.captures("2024-06-15").expect("should match");
        assert_eq!(captures.name("year").unwrap().as_str(), "2024");
        assert_eq!(captures.name("month").unwrap().as_str(), "06");
        assert_eq!(captures.name("day").unwrap().as_str(), "15");
        let names = re.capture_names().flatten().collect::<Vec<_>>();
        assert_eq!(names, vec!["year", "month", "day"]);
    }

    #[test]
    fn replace_all_with_callback_uses_named_groups() {
        let lua = Lua::new();
        let re = Regex::new(r"(?<first>\w+)\s+(?<second>\w+)").unwrap();
        let callback = lua
            .load(
                r"
                return function(matched, groups)
                    return groups.second .. ' ' .. groups.first .. ' (' .. matched .. ')'
                end
            ",
            )
            .call::<LuaFunction>(())
            .unwrap();
        let replaced = replace_all_with_callback(&lua, &re, "hello world", &callback).unwrap();
        assert_eq!(replaced, "world hello (hello world)");
    }

    #[test]
    fn replace_all_with_callback_can_keep_original() {
        let lua = Lua::new();
        let re = Regex::new(r"\d+").unwrap();
        let callback = lua
            .load("return function(matched, groups) if #matched > 2 then return nil end return 'n' end")
            .call::<LuaFunction>(())
            .unwrap();
        let replaced = replace_all_with_callback(&lua, &re, "1 22 333", &callback).unwrap();
        assert_eq!(replaced, "n n 333");
    }
}
