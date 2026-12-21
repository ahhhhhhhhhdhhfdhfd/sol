use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt::{self, Write as _};

use mlua::prelude::*;

use super::metamethods::get_table_metavalues;
use super::{
    basic::{is_plain_string_key, write_value_styled},
    config::ValueFormatConfig,
    style::{STYLE_DIM, write_styled},
};

const INDENT: &str = "    ";

/**
    Representation of a pointer in memory to a Lua value.
*/
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct LuaValueId(usize);

impl From<&LuaValue> for LuaValueId {
    fn from(value: &LuaValue) -> Self {
        Self(value.to_pointer() as usize)
    }
}

impl From<&LuaTable> for LuaValueId {
    fn from(table: &LuaTable) -> Self {
        Self(table.to_pointer() as usize)
    }
}

/// Appends `depth` levels of indentation to `out` without allocating.
fn write_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str(INDENT);
    }
}

/// Core recursive formatter: writes straight into `out` so nested values
/// never round-trip through intermediate `String`s.
pub(crate) fn write_value_recursive(
    out: &mut String,
    value: &LuaValue,
    config: &ValueFormatConfig,
    visited: &mut HashSet<LuaValueId>,
    depth: usize,
) -> fmt::Result {
    if let LuaValue::Table(t) = value {
        let meta = get_table_metavalues(t);
        if meta.typename.is_some() || meta.tostringed.is_some() {
            write!(
                out,
                "{}",
                TableLabel {
                    typename: meta.typename.as_deref(),
                    tostringed: meta.tostringed.as_deref(),
                }
            )?;
        } else if depth >= config.max_depth {
            write_styled(out, &STYLE_DIM, "{ ... }")?;
        } else if !visited.insert(LuaValueId::from(t)) {
            write_styled(out, &STYLE_DIM, "{ recursive }")?;
        } else {
            write_styled(out, &STYLE_DIM, "{")?;

            // The array part covers sequential keys; the minimum keeps
            // hash-heavy tables from regrowing the pair buffer.
            let mut values = Vec::with_capacity(t.raw_len().max(8));
            values.extend(
                t.clone()
                    .pairs::<LuaValue, LuaValue>()
                    .map(|res| res.expect("conversion to LuaValue should never fail")),
            );

            let is_empty = values.is_empty();
            // The array part iterates in order already: when the keys are
            // exactly 1..n, sorting cannot change anything.
            let mut is_array = is_array_keyed(&values);
            if !is_array {
                sort_for_formatting(&mut values);
                is_array = is_array_keyed(&values);
            }

            if is_empty {
                out.push(' ');
                write_styled(out, &STYLE_DIM, "}")?;
            } else {
                out.push('\n');
                if is_array {
                    write_array(out, values, config, visited, depth)?;
                } else {
                    write_table(out, values, config, visited, depth)?;
                }
                out.push('\n');
                write_indent(out, depth);
                write_styled(out, &STYLE_DIM, "}")?;
            }

            visited.remove(&LuaValueId::from(t));
        }
    } else {
        let prefer_plain = depth == 0;
        write_value_styled(out, value, prefer_plain)?;
    }
    Ok(())
}

fn is_array_keyed(values: &[(LuaValue, LuaValue)]) -> bool {
    values
        .iter()
        .enumerate()
        .all(|(i, (key, _))| key.as_integer().is_some_and(|x| x as i64 == i as i64 + 1))
}

fn sort_for_formatting(values: &mut [(LuaValue, LuaValue)]) {
    values.sort_by(|(a, _), (b, _)| {
        if a.type_name() == b.type_name() {
            // If we have the same type, sort either numerically or alphabetically
            match (a, b) {
                (LuaValue::Integer(a), LuaValue::Integer(b)) => a.cmp(b),
                // NaN keys have no ordering; treat as equal rather
                // than panicking while formatting for print/error.
                (LuaValue::Number(a), LuaValue::Number(b)) => {
                    a.partial_cmp(b).unwrap_or(Ordering::Equal)
                }
                (LuaValue::String(a), LuaValue::String(b)) => a.to_str().ok().cmp(&b.to_str().ok()),
                _ => Ordering::Equal,
            }
        } else {
            // If we have different types, sort numbers first, then strings, then others
            a.is_number()
                .cmp(&b.is_number())
                .then_with(|| a.is_string().cmp(&b.is_string()))
        }
    });
}

fn write_array(
    out: &mut String,
    values: Vec<(LuaValue, LuaValue)>,
    config: &ValueFormatConfig,
    visited: &mut HashSet<LuaValueId>,
    depth: usize,
) -> fmt::Result {
    for (i, (_, value)) in values.into_iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        write_indent(out, 1 + depth);
        write_value_recursive(out, &value, config, visited, depth + 1)?;
        write_styled(out, &STYLE_DIM, ",")?;
    }
    Ok(())
}

fn write_table(
    out: &mut String,
    values: Vec<(LuaValue, LuaValue)>,
    config: &ValueFormatConfig,
    visited: &mut HashSet<LuaValueId>,
    depth: usize,
) -> fmt::Result {
    for (i, (key, value)) in values.into_iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        write_indent(out, 1 + depth);
        // Keep the string borrow guard in this scope; `as_deref` reborrows it.
        let key_str = match &key {
            LuaValue::String(s) => s.to_str().ok(),
            _ => None,
        };
        if let Some(plain_key) = key_str.as_deref().filter(|k| is_plain_string_key(k)) {
            out.push_str(plain_key);
            out.push(' ');
            write_styled(out, &STYLE_DIM, "=")?;
            out.push(' ');
        } else {
            write_styled(out, &STYLE_DIM, "[")?;
            write_value_recursive(out, &key, config, visited, depth + 1)?;
            write_styled(out, &STYLE_DIM, "]")?;
            out.push(' ');
            write_styled(out, &STYLE_DIM, "=")?;
            out.push(' ');
        }
        write_value_recursive(out, &value, config, visited, depth + 1)?;
        write_styled(out, &STYLE_DIM, ",")?;
    }
    Ok(())
}

/// `Display` adapter for the `<type(...)>` label used when a table has
/// `__type` / `__tostring` metavalues. Unlike the plain-value label, a
/// `__tostring`-only table prints the string without angle brackets.
struct TableLabel<'a> {
    typename: Option<&'a str>,
    tostringed: Option<&'a str>,
}

impl fmt::Display for TableLabel<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.typename, self.tostringed) {
            (Some(typename), Some(tostringed)) => write!(f, "<{typename}({tostringed})>"),
            (Some(typename), None) => write!(f, "<{typename}>"),
            (None, Some(tostringed)) => f.write_str(tostringed),
            (None, None) => Ok(()),
        }
    }
}
