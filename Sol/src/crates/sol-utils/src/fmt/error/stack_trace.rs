use std::fmt;
use std::str::FromStr;

fn has_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn parse_path(s: &str) -> Option<(&str, &str)> {
    // Chunk names loaded from strings usually look like `[string "PATH"]:line:`
    if let Some(rest) = s.strip_prefix("[string \"")
        && let Some((path, after)) = rest.split_once("\"]:")
    {
        return Some((path, after));
    }

    // Otherwise this is a bare path like `C:\dir\file:line:` so we will skip a
    // leading Windows drive letter prefix before locating the separating colon.
    let search_start = usize::from(has_windows_drive_prefix(s)) * 2;
    let colon = search_start + s[search_start..].find(':')?;
    Some((&s[..colon], &s[colon + 1..]))
}

fn parse_function_name(s: &str) -> Option<&str> {
    // mlua compat `luaL_traceback` style: `in function 'name'`
    if let Some(name) = s
        .strip_prefix("in function '")
        .and_then(|s| s.strip_suffix('\''))
    {
        return Some(name);
    }
    // Luau `debug.traceback` style: `function name`
    if let Some(name) = s.strip_prefix("function ") {
        let name = name.trim();
        if !name.is_empty() && !name.contains(char::is_whitespace) {
            return Some(name);
        }
    }
    // NOTE: `in function <path:line>` (compat51 anonymous Lua frames)
    // carries no usable name; the line number is already shown.
    None
}

fn parse_line_number(s: &str) -> (Option<usize>, &str) {
    // Compat style: `17: in function 'f'` / `17:` (trailing colon, no name)
    if let Some((before, after)) = s.split_once(':')
        && let Ok(line) = before.parse::<usize>()
    {
        return (Some(line), after.trim());
    }
    // Luau style: `17 function f` / bare `17`
    let digits: usize = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0
        && s[digits..]
            .chars()
            .next()
            .is_none_or(|c| c == ' ' || c == '\t')
        && let Ok(line) = s[..digits].parse::<usize>()
    {
        return (Some(line), s[digits..].trim());
    }
    (None, s)
}

fn is_skipping_line(s: &str) -> bool {
    // mlua compat emits `\t...\t(skipping N levels)` past ~21 frames.
    s.trim_start().starts_with("...") && s.contains("(skipping ")
}

/**
    Source of a stack trace line parsed from a [`LuaError`].
*/
#[derive(Debug, Default, Clone, Copy)]
pub enum StackTraceSource {
    /// Error originated from a C / Rust function.
    C,
    /// Error originated from a Lua (user) function.
    #[default]
    Lua,
}

impl StackTraceSource {
    /**
        Returns `true` if the error originated from a C / Rust function, `false` otherwise.
    */
    #[must_use]
    pub const fn is_c(self) -> bool {
        matches!(self, Self::C)
    }

    /**
        Returns `true` if the error originated from a Lua (user) function, `false` otherwise.
    */
    #[must_use]
    pub const fn is_lua(self) -> bool {
        matches!(self, Self::Lua)
    }
}

/**
    Stack trace line parsed from a [`LuaError`].
*/
#[derive(Debug, Default, Clone)]
pub struct StackTraceLine {
    source: StackTraceSource,
    path: Option<String>,
    line_number: Option<usize>,
    function_name: Option<String>,
    // Verbatim line for frames that carry no path/line/function of their
    // own, e.g. mlua's `...\t(skipping N levels)` depth-cap marker.
    raw: Option<String>,
}

impl StackTraceLine {
    /**
        Returns the source of the stack trace line.
    */
    #[must_use]
    pub fn source(&self) -> StackTraceSource {
        self.source
    }

    /**
        Returns the path, if it exists.
    */
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /**
        Returns the line number, if it exists.
    */
    #[must_use]
    pub fn line_number(&self) -> Option<usize> {
        self.line_number
    }

    /**
        Returns the function name, if it exists.
    */
    #[must_use]
    pub fn function_name(&self) -> Option<&str> {
        self.function_name.as_deref()
    }

    /**
        Returns `true` if the stack trace line contains no "useful" information, `false` otherwise.

        Useful information is determined as one of:

        - A path
        - A line number
        - A function name
    */
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.path.is_none()
            && self.line_number.is_none()
            && self.function_name.is_none()
            && self.raw.is_none()
    }

    /**
        Returns the verbatim line, if this frame was preserved as-is
        (e.g. a `(skipping N levels)` depth-cap marker).
    */
    #[must_use]
    pub fn raw(&self) -> Option<&str> {
        self.raw.as_deref()
    }
}

impl FromStr for StackTraceLine {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if is_skipping_line(s) {
            return Ok(Self {
                source: StackTraceSource::Lua,
                path: None,
                line_number: None,
                function_name: None,
                raw: Some(s.trim().to_string()),
            });
        }
        // Compat style `[C]: in function 'f'` and Luau style
        // `[C] function f` / bare `[C]`.
        if let Some(after) = s.strip_prefix("[C]: ").or_else(|| s.strip_prefix("[C] ")) {
            let function_name = parse_function_name(after.trim()).map(ToString::to_string);

            Ok(Self {
                source: StackTraceSource::C,
                path: None,
                line_number: None,
                function_name,
                raw: None,
            })
        } else if s.trim() == "[C]" || s.trim() == "[C]:" {
            Ok(Self {
                source: StackTraceSource::C,
                path: None,
                line_number: None,
                function_name: None,
                raw: None,
            })
        } else if let Some((path, after)) = parse_path(s) {
            let (line_number, after) = parse_line_number(after);
            let function_name = parse_function_name(after.trim()).map(ToString::to_string);

            Ok(Self {
                source: StackTraceSource::Lua,
                path: Some(path.to_string()),
                line_number,
                function_name,
                raw: None,
            })
        } else {
            Err(String::from("unknown format"))
        }
    }
}

impl fmt::Display for StackTraceLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(raw) = self.raw.as_deref() {
            return write!(f, "{raw}");
        }
        if matches!(self.source, StackTraceSource::C) {
            write!(f, "Script '[C]'")?;
        } else {
            write!(f, "Script '{}'", self.path.as_deref().unwrap_or("[?]"))?;
            if let Some(line_number) = self.line_number {
                write!(f, ", Line {line_number}")?;
            }
        }
        if let Some(function_name) = self.function_name.as_deref() {
            write!(f, " - function '{function_name}'")?;
        }
        Ok(())
    }
}

/**
    Stack trace parsed from a [`LuaError`].
*/
#[derive(Debug, Default, Clone)]
pub struct StackTrace {
    lines: Vec<StackTraceLine>,
}

impl StackTrace {
    /**
        Returns the individual stack trace lines.
    */
    #[must_use]
    pub fn lines(&self) -> &[StackTraceLine] {
        &self.lines
    }

    /**
        Returns the individual stack trace lines, mutably.
    */
    #[must_use]
    pub fn lines_mut(&mut self) -> &mut Vec<StackTraceLine> {
        &mut self.lines
    }
}

impl FromStr for StackTrace {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // mlua compat and genuine `luaL_traceback` emit a
        // `stack traceback:` header, and stock Luau CLI uncaught output
        // uses `stacktrace:`. Genuine Luau `debug.traceback` has NO
        // header at all - just an optional message line, then
        // `path:line function name` frames (host-pinned).
        let after = strip_traceback_header(s);
        let has_header = after.is_some();
        let after = after.unwrap_or(s);

        // One line per newline at most; reserving up front keeps a long
        // traceback from reallocating the line buffer several times.
        let mut lines = Vec::with_capacity(after.bytes().filter(|b| *b == b'\n').count() + 1);
        let mut seen_frame = has_header;
        for line in after.trim().lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match line.parse::<StackTraceLine>() {
                Ok(parsed) => {
                    seen_frame = true;
                    lines.push(parsed);
                }
                // Without a header the traceback starts with the
                // message it was created with, which is not a frame.
                Err(_) if !seen_frame => continue,
                // A single unrecognised frame must not discard the
                // whole trace: preserve it verbatim instead of failing.
                Err(_) => lines.push(StackTraceLine {
                    source: StackTraceSource::Lua,
                    path: None,
                    line_number: None,
                    function_name: None,
                    raw: Some(line.to_string()),
                }),
            }
        }
        Ok(StackTrace { lines })
    }
}

/// Strips a traceback header, returning everything after it.
///
/// The last occurrence wins so a message that itself contains the header
/// text does not swallow the genuine traceback that follows it.
fn strip_traceback_header(s: &str) -> Option<&str> {
    let mut start: Option<usize> = None;
    for marker in ["stack traceback:", "stacktrace:"] {
        if s.starts_with(marker) {
            start = Some(0);
        }
        if let Some(pos) = rfind_line_anchored(s, marker) {
            start = Some(start.map_or(pos, |prev| prev.max(pos)));
        }
    }
    start.map(|at| &s[at..])
}

/// Finds the last occurrence of `marker` that begins a line, i.e. is
/// preceded by `\n`. Equivalent to `s.rfind(&format!("\n{marker}"))`
/// followed by `+ 1`, without building the search string.
pub(super) fn rfind_line_anchored(s: &str, marker: &str) -> Option<usize> {
    let mut end = s.len();
    while let Some(pos) = s[..end].rfind(marker) {
        if pos > 0 && s.as_bytes()[pos - 1] == b'\n' {
            return Some(pos);
        }
        end = pos;
    }
    None
}
