use mlua::prelude::*;

use sol_utils::process::ProcessArgs;

/**
    Creates the `process.args` table.

    The table itself is the exact argv slice as a read-only array, so
    `#args`, `args[i]`, `ipairs`, `pairs` and `table.concat` see nothing
    but arguments. Helper functions live in the metatable and are
    therefore invisible to iteration:

    * `args.get(index)` - argument at a 1-based index, negative counts
      from the end, `nil` when out of range
    * `args.slice(from, to)` - new table with the inclusive 1-based range,
      clamped exactly like `string.sub`
    * `args.count` - number of arguments (same as `#args`)
    * `args.iter()` - stateless iterator yielding `index, argument`
    * `args.quote(argument)` - quote one argument for a Windows command line
    * `args.unquote(line)` - parse a Windows command line back into a table
      of arguments (`CommandLineToArgvW` rules, without its argv[0] quirk)
*/
///
/// # Errors
///
/// Errors when the helper functions or metatable cannot be created.
pub fn create_args_table(lua: &Lua, args: ProcessArgs) -> LuaResult<LuaTable> {
    // The visible table is already filtered to arguments that are valid OS
    // values, so the helpers index the same list the guest sees.
    let values = args.all_bytes();

    let table = lua.create_table_with_capacity(values.len(), 0)?;
    for value in &values {
        table.raw_push(lua.create_string(value)?)?;
    }

    let helpers = lua.create_table()?;
    helpers.set("count", values.len())?;

    // The helpers read the already-built array instead of keeping their own
    // copies of every argument: each string is created once, and a helper
    // call is a table lookup instead of a fresh Lua string.
    let get_table = table.clone();
    helpers.set(
        "get",
        lua.create_function(move |_, index: i64| {
            match resolve_index(index, get_table.raw_len()) {
                Some(index) => get_table.raw_get::<LuaValue>(index + 1),
                None => Ok(LuaValue::Nil),
            }
        })?,
    )?;

    let slice_table = table.clone();
    helpers.set(
        "slice",
        lua.create_function(move |lua, (from, to): (i64, i64)| {
            let (from, to) = resolve_range(from, to, slice_table.raw_len());
            let tab = lua.create_table_with_capacity(to.saturating_sub(from), 0)?;
            for index in from..to {
                tab.raw_push(slice_table.raw_get::<LuaValue>(index + 1)?)?;
            }
            Ok(tab)
        })?,
    )?;

    let iter_table = table.clone();
    helpers.set(
        "iter",
        lua.create_function(move |lua, (): ()| {
            let mut entries = 1..=iter_table.raw_len();
            let table = iter_table.clone();
            lua.create_function_mut(move |_, (): ()| match entries.next() {
                Some(index) => Ok((
                    LuaValue::Integer(index as i64),
                    table.raw_get::<LuaValue>(index)?,
                )),
                None => Ok((LuaValue::Nil, LuaValue::Nil)),
            })
        })?,
    )?;

    helpers.set(
        "quote",
        lua.create_function(|lua, argument: LuaString| {
            lua.create_string(quote_windows_arg(&argument.as_bytes()))
        })?,
    )?;

    helpers.set(
        "unquote",
        lua.create_function(|lua, line: LuaString| {
            let parsed = unquote_windows(&line.as_bytes());
            let tab = lua.create_table_with_capacity(parsed.len(), 0)?;
            for argument in parsed {
                tab.raw_push(lua.create_string(argument)?)?;
            }
            Ok(tab)
        })?,
    )?;

    let meta = lua.create_table()?;
    meta.set("__index", helpers)?;

    // Metatable first - a read-only table can no longer take one.
    table.set_metatable(Some(meta))?;
    table.set_readonly(true);

    Ok(table)
}

fn resolve_index(index: i64, len: usize) -> Option<usize> {
    if index == 0 {
        return None;
    }
    let len = i64::try_from(len).ok()?;
    let zero_based = if index > 0 { index - 1 } else { len + index };
    if (0..len).contains(&zero_based) {
        usize::try_from(zero_based).ok()
    } else {
        None
    }
}

/// Resolves a `string.sub`-style inclusive range into a `[from, to)` pair.
fn resolve_range(from: i64, to: i64, len: usize) -> (usize, usize) {
    let len_i = i64::try_from(len).unwrap_or(i64::MAX);
    let from = match from {
        n if n > 0 => n,
        0 => 1,
        n => (len_i + n + 1).max(1),
    }
    .min(len_i + 1);
    let to = match to {
        n if n > 0 => n,
        0 => 0,
        n => len_i + n + 1,
    }
    .clamp(0, len_i);
    let from = usize::try_from(from - 1).unwrap_or(0).min(len);
    let to = usize::try_from(to).unwrap_or(0).min(len);
    if from >= to { (from, from) } else { (from, to) }
}

/// Quotes a single argument using the MSVCRT / `CommandLineToArgvW` rules.
fn quote_windows_arg(argument: &[u8]) -> Vec<u8> {
    if argument.is_empty() {
        return b"\"\"".to_vec();
    }

    let needs_quotes = argument
        .iter()
        .any(|&byte| matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | b'"'));
    if !needs_quotes {
        return argument.to_vec();
    }

    let mut quoted = Vec::with_capacity(argument.len() + 2);
    quoted.push(b'"');

    let mut backslashes = 0usize;
    for &byte in argument {
        match byte {
            b'\\' => backslashes += 1,
            b'"' => {
                push_repeated(&mut quoted, b'\\', backslashes * 2 + 1);
                quoted.push(b'"');
                backslashes = 0;
            }
            byte => {
                push_repeated(&mut quoted, b'\\', backslashes);
                backslashes = 0;
                quoted.push(byte);
            }
        }
    }

    // Backslashes in front of the closing quote must be doubled so the
    // parser does not read them as an escape sequence.
    push_repeated(&mut quoted, b'\\', backslashes * 2);
    quoted.push(b'"');

    quoted
}

/// Parses a Windows command line into arguments, following the generic
/// `CommandLineToArgvW` rules (the argv[0] special case is not applied).
fn unquote_windows(line: &[u8]) -> Vec<Vec<u8>> {
    let mut arguments = Vec::new();
    let mut rest = line;

    loop {
        while matches!(rest.first(), Some(b' ' | b'\t')) {
            rest = &rest[1..];
        }
        if rest.is_empty() {
            break;
        }

        let mut argument = Vec::new();
        let mut in_quotes = false;

        while let Some(byte) = rest.first().copied() {
            match byte {
                b'\\' => {
                    let mut count = 0;
                    while rest.first() == Some(&b'\\') {
                        count += 1;
                        rest = &rest[1..];
                    }
                    if rest.first() == Some(&b'"') {
                        push_repeated(&mut argument, b'\\', count / 2);
                        if count % 2 == 1 {
                            argument.push(b'"');
                            rest = &rest[1..];
                        }
                    } else {
                        push_repeated(&mut argument, b'\\', count);
                    }
                }
                b'"' => {
                    rest = &rest[1..];
                    if in_quotes && rest.first() == Some(&b'"') {
                        argument.push(b'"');
                        rest = &rest[1..];
                    } else {
                        in_quotes = !in_quotes;
                    }
                }
                b' ' | b'\t' if !in_quotes => break,
                byte => {
                    argument.push(byte);
                    rest = &rest[1..];
                }
            }
        }

        arguments.push(argument);
    }

    arguments
}

fn push_repeated(buffer: &mut Vec<u8>, byte: u8, count: usize) {
    for _ in 0..count {
        buffer.push(byte);
    }
}

#[cfg(test)]
mod tests {
    use super::{quote_windows_arg, resolve_index, resolve_range, unquote_windows};

    fn quote(argument: &str) -> String {
        String::from_utf8(quote_windows_arg(argument.as_bytes())).unwrap()
    }

    fn unquote(line: &str) -> Vec<String> {
        unquote_windows(line.as_bytes())
            .into_iter()
            .map(|argument| String::from_utf8(argument).unwrap())
            .collect()
    }

    #[test]
    fn plain_arguments_stay_plain() {
        assert_eq!(quote("hello"), "hello");
        assert_eq!(quote("--flag=value"), "--flag=value");
        assert_eq!(quote(r"C:\no_space\here"), r"C:\no_space\here");
    }

    #[test]
    fn empty_argument_is_quoted() {
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    fn spaces_wrap_in_quotes() {
        assert_eq!(quote("hello world"), "\"hello world\"");
        assert_eq!(quote("a\tb"), "\"a\tb\"");
    }

    #[test]
    fn embedded_quote_is_escaped() {
        assert_eq!(quote("say \"hi\""), "\"say \\\"hi\\\"\"");
    }

    #[test]
    fn trailing_backslashes_are_doubled_when_quoted() {
        assert_eq!(quote(r"C:\a b\"), r#""C:\a b\\""#);
    }

    #[test]
    fn backslash_runs_before_quotes() {
        // Backslashes outside of a quoted section are left alone.
        assert_eq!(quote(r"a\\"), r"a\\");

        // 2n backslashes followed by a quote become 2n+1 backslashes and
        // an escaped quote.
        let quoted = quote("a\\\\\"b");
        let mut expected = String::from("\"a");
        expected.push_str(&"\\".repeat(5));
        expected.push('"');
        expected.push_str("b\"");
        assert_eq!(quoted, expected);
    }

    #[test]
    fn unquote_splits_on_whitespace() {
        assert_eq!(unquote("a b  c"), vec!["a", "b", "c"]);
        assert_eq!(unquote("   "), Vec::<String>::new());
    }

    #[test]
    fn unquote_respects_quotes() {
        assert_eq!(unquote("\"a b\" c"), vec!["a b", "c"]);
        assert_eq!(unquote("\"a\"\"b\""), vec!["a\"b"]);
        assert_eq!(unquote("\"\""), vec![""]);
    }

    #[test]
    fn unquote_handles_backslashes() {
        assert_eq!(unquote(r#"a\\b"#), vec![r"a\\b"]);
        assert_eq!(unquote(r#"a\"b"#), vec![r#"a"b"#]);
        assert_eq!(unquote(r#""a\\b""#), vec![r"a\\b"]);
        // Only backslashes immediately before a quote collapse.
        assert_eq!(unquote(r#""a\\\"b""#), vec![r#"a\"b"#]);
    }

    #[test]
    fn round_trips() {
        let arguments = [
            "plain",
            "",
            "with space",
            "with \"quote\"",
            r"C:\trailing\",
            "tab\there",
            "back\\slash",
        ];
        let quoted = arguments
            .iter()
            .map(|argument| quote(argument))
            .collect::<Vec<_>>()
            .join(" ");
        let parsed = unquote(&quoted);
        assert_eq!(parsed, arguments);
    }

    #[test]
    fn index_resolution() {
        assert_eq!(resolve_index(1, 3), Some(0));
        assert_eq!(resolve_index(3, 3), Some(2));
        assert_eq!(resolve_index(-1, 3), Some(2));
        assert_eq!(resolve_index(-3, 3), Some(0));
        assert_eq!(resolve_index(0, 3), None);
        assert_eq!(resolve_index(4, 3), None);
        assert_eq!(resolve_index(-4, 3), None);
        assert_eq!(resolve_index(1, 0), None);
    }

    #[test]
    fn range_resolution() {
        assert_eq!(resolve_range(1, 2, 3), (0, 2));
        assert_eq!(resolve_range(2, -1, 3), (1, 3));
        assert_eq!(resolve_range(-2, -1, 3), (1, 3));
        assert_eq!(resolve_range(0, 0, 3), (0, 0));
        assert_eq!(resolve_range(3, 1, 3), (2, 2));
        assert_eq!(resolve_range(1, 9, 3), (0, 3));
        assert_eq!(resolve_range(5, 9, 3), (3, 3));
        assert_eq!(resolve_range(1, 2, 0), (0, 0));
    }
}
