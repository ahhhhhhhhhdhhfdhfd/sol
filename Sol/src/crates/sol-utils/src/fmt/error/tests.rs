use mlua::prelude::*;

use crate::fmt::ErrorComponents;

fn new_lua_runtime_error() -> LuaResult<()> {
    let lua = Lua::new();

    lua.globals()
        .set(
            "f",
            LuaFunction::wrap(|(): ()| Err::<(), _>(LuaError::runtime("oh no, a runtime error"))),
        )
        .unwrap();

    lua.load("f()").set_name("chunk_name").eval()
}

fn new_lua_script_error() -> LuaResult<()> {
    let lua = Lua::new();

    lua.load(
        "local function inner()\
        \n    error(\"oh no, a script error\")\
        \nend\
        \n\
        \nlocal function outer()\
        \n    inner()\
        \nend\
        \n\
        \nouter()\
        ",
    )
    .set_name("chunk_name")
    .eval()
}

// Tests for error context stack
mod context {
    use super::*;

    #[test]
    fn preserves_original() {
        let lua_error = new_lua_runtime_error()
            .context("additional context")
            .unwrap_err();
        let components = ErrorComponents::from(lua_error);

        assert_eq!(components.messages()[0], "additional context");
        assert_eq!(components.messages()[1], "oh no, a runtime error");
    }

    #[test]
    fn preserves_levels() {
        // NOTE: The behavior in mlua is to preserve a single level of context
        // and not all levels (context gets replaced on each call to `context`)
        let lua_error = new_lua_runtime_error()
            .context("level 1")
            .context("level 2")
            .context("level 3")
            .unwrap_err();
        let components = ErrorComponents::from(lua_error);

        assert_eq!(
            components.messages(),
            &["level 3", "oh no, a runtime error"]
        );
    }
}

// Tests for error components struct: separated messages + stack trace
mod error_components {
    use super::*;

    #[test]
    fn message() {
        let lua_error = new_lua_runtime_error().unwrap_err();
        let components = ErrorComponents::from(lua_error);

        assert_eq!(components.messages()[0], "oh no, a runtime error");
    }

    #[test]
    fn stack_begin_end() {
        let lua_error = new_lua_runtime_error().unwrap_err();
        let formatted = format!("{}", ErrorComponents::from(lua_error));

        assert!(formatted.contains("Stack Begin"));
        assert!(formatted.contains("Stack End"));
    }

    #[test]
    fn stack_lines() {
        let lua_error = new_lua_runtime_error().unwrap_err();
        let components = ErrorComponents::from(lua_error);

        let mut lines = components.trace().unwrap().lines().iter();
        let line_1 = lines.next().unwrap().to_string();
        let line_2 = lines.next().unwrap().to_string();
        assert!(lines.next().is_none());

        assert_eq!(line_1, "Script '[C]' - function 'f'");
        assert_eq!(line_2, "Script 'chunk_name', Line 1");
    }
}

// Tests for parsing individual stack trace lines
mod stack_trace_lines {
    use crate::fmt::StackTraceLine;

    #[test]
    fn unix_chunk_name() {
        let line: StackTraceLine = "chunk_name:1: in function 'f'".parse().unwrap();
        assert_eq!(line.path(), Some("chunk_name"));
        assert_eq!(line.line_number(), Some(1));
    }

    #[test]
    fn windows_drive_path_is_not_truncated() {
        // Regression test for #355 - the drive-letter colon must not be
        // treated as the separator between the path and the line number.
        let line: StackTraceLine = r"D:\Stuff\test:3: in function 'foo'".parse().unwrap();
        assert_eq!(line.path(), Some(r"D:\Stuff\test"));
        assert_eq!(line.line_number(), Some(3));
    }

    #[test]
    fn windows_drive_path_forward_slashes() {
        let line: StackTraceLine = "C:/dir/file:42:".parse().unwrap();
        assert_eq!(line.path(), Some("C:/dir/file"));
        assert_eq!(line.line_number(), Some(42));
    }

    #[test]
    fn braced_windows_drive_path() {
        let line: StackTraceLine = "[string \"C:\\dir\\file\"]:7:".parse().unwrap();
        assert_eq!(line.path(), Some("C:\\dir\\file"));
        assert_eq!(line.line_number(), Some(7));
    }

    #[test]
    fn braced_unix_path() {
        let line: StackTraceLine = "[string \"chunk_name\"]:1:".parse().unwrap();
        assert_eq!(line.path(), Some("chunk_name"));
        assert_eq!(line.line_number(), Some(1));
    }

    // Stock Luau `debug.traceback` frame shapes (host-pinned):
    // `[C] function error`, `path:17 function rec`, bare `path:17`.
    #[test]
    fn luau_c_frame() {
        let line: StackTraceLine = "[C] function error".parse().unwrap();
        assert!(line.source().is_c());
        assert_eq!(line.function_name(), Some("error"));
    }

    #[test]
    fn luau_named_frame() {
        let line: StackTraceLine = "some/path.lua:17 function rec".parse().unwrap();
        assert!(line.source().is_lua());
        assert_eq!(line.path(), Some("some/path.lua"));
        assert_eq!(line.line_number(), Some(17));
        assert_eq!(line.function_name(), Some("rec"));
    }

    #[test]
    fn luau_unnamed_frame() {
        let line: StackTraceLine = "some/path.lua:17".parse().unwrap();
        assert_eq!(line.path(), Some("some/path.lua"));
        assert_eq!(line.line_number(), Some(17));
        assert_eq!(line.function_name(), None);
    }

    #[test]
    fn compat_anonymous_frame() {
        // mlua compat renders unnamed Lua frames as
        // `in function <path:linedefined>`; path/line must survive.
        let line: StackTraceLine = "some/path.lua:3: in function <some/path.lua:1>"
            .parse()
            .unwrap();
        assert_eq!(line.path(), Some("some/path.lua"));
        assert_eq!(line.line_number(), Some(3));
    }

    #[test]
    fn skipping_marker_preserved() {
        // mlua compat caps traces at 10 + 11 frames and inserts
        // `...\t(skipping N levels)`; the marker must not discard
        // the surrounding genuine frames.
        let trace: crate::fmt::StackTrace =
            "stack traceback:\n\t[C]: in function 'error'\n\t...\t(skipping 4 levels)\n\tfile.lua:9:"
                .parse()
                .unwrap();
        let lines = trace.lines();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].function_name(), Some("error"));
        assert!(lines[1].to_string().contains("(skipping 4 levels)"));
        assert_eq!(lines[2].line_number(), Some(9));
    }
}

// Tests for general formatting
mod general {
    use super::*;

    #[test]
    fn message_does_not_contain_location() {
        let lua_error = new_lua_script_error().unwrap_err();

        let components = ErrorComponents::from(lua_error);
        let trace = components.trace().unwrap();

        let first_message = components.messages().first().unwrap();
        let first_lua_stack_line = trace
            .lines()
            .iter()
            .find(|line| line.source().is_lua())
            .unwrap();

        let location_prefix = format!(
            "[string \"{}\"]:{}:",
            first_lua_stack_line.path().unwrap(),
            first_lua_stack_line.line_number().unwrap()
        );

        assert!(!first_message.starts_with(&location_prefix));
    }

    #[test]
    fn bare_path_prefix_stripped() {
        // Sol loads chunks with an `=`-prefixed name, so the raw
        // error prefix is the bare `path:line:` form (not
        // `[string "path"]:line:`). It must still be stripped so
        // the location is not printed twice.
        let lua = Lua::new();
        let lua_error = lua
            .load("error(\"boom\")")
            .set_name("=chunk_name")
            .eval::<()>()
            .unwrap_err();
        let components = ErrorComponents::from(lua_error);
        let first_message = components.messages().first().unwrap();
        assert!(
            !first_message.starts_with("chunk_name:"),
            "message kept bare prefix: {first_message:?}"
        );
        assert_eq!(first_message, "boom");
    }

    #[test]
    fn deep_trace_parses_all_frames() {
        // 25-frame compat-style trace (10 + skipping + 11 + header
        // frames): every parseable frame must survive.
        let mut src = String::from("stack traceback:");
        for i in 1..=10 {
            src.push_str(&format!("\n\tfile{i}.lua:{i}: in function 'f{i}'"));
        }
        src.push_str("\n\t...\t(skipping 4 levels)");
        for i in 11..=21 {
            src.push_str(&format!("\n\tfile{i}.lua:{i}: in function 'f{i}'"));
        }
        let trace: crate::fmt::StackTrace = src.parse().unwrap();
        assert_eq!(trace.lines().len(), 22);
        assert_eq!(trace.lines()[0].line_number(), Some(1));
        assert_eq!(trace.lines().last().unwrap().line_number(), Some(21));
    }

    #[test]
    fn traceback_marker_in_message_is_preserved() {
        // luaL_traceback appends its own "\nstack traceback:" after the
        // message; an error raised with traceback text in its message
        // must not be chopped at the first marker.
        let lua_error = LuaError::runtime(
            "boom\nstack traceback: fake\nstack traceback:\n\t[C] function error\n\tchunk_name:3: in function 'f'",
        );
        let components = ErrorComponents::from(lua_error);
        assert_eq!(components.messages(), &["boom\nstack traceback: fake"]);
        let trace = components.trace().unwrap();
        assert_eq!(trace.lines().len(), 2);
    }

    #[test]
    fn headerless_luau_traceback_parses() {
        // Genuine Luau `debug.traceback("MSG")` has no header and starts
        // with the message; the message line is not a frame.
        let trace: crate::fmt::StackTrace =
            "MSG\nsome/path.lua:17 function rec\nsome/path.lua:18\n"
                .parse()
                .unwrap();
        assert_eq!(trace.lines().len(), 2);
        assert_eq!(trace.lines()[0].path(), Some("some/path.lua"));
        assert_eq!(trace.lines()[0].function_name(), Some("rec"));
        assert_eq!(trace.lines()[1].line_number(), Some(18));
    }

    #[test]
    fn leading_empty_c_frames_are_dropped() {
        let lua_error = LuaError::CallbackError {
            traceback: String::from(
                "stack traceback:\n\t[C]:\n\t[C]:\n\t[C]: in function 'f'\n\tfile.lua:1:",
            ),
            cause: std::sync::Arc::new(LuaError::runtime("boom")),
        };
        let components = ErrorComponents::from(lua_error);
        let lines = components.trace().unwrap().lines();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].source().is_c());
        assert_eq!(lines[0].function_name(), Some("f"));
        assert_eq!(lines[1].line_number(), Some(1));
    }

    #[test]
    fn no_redundant_c_mentions() {
        let lua_error = new_lua_script_error().unwrap_err();

        let components = ErrorComponents::from(lua_error);
        let trace = components.trace().unwrap();

        let c_stack_lines = trace
            .lines()
            .iter()
            .filter(|line| line.source().is_c())
            .collect::<Vec<_>>();

        assert_eq!(c_stack_lines.len(), 1); // Just the "error" call
    }
}
