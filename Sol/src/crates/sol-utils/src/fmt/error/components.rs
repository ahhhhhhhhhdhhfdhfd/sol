use std::{
    fmt::{self, Write as _},
    str::FromStr,
    sync::{Arc, LazyLock},
};

use console::style;
use mlua::prelude::*;

use super::StackTrace;
use super::stack_trace::rfind_line_anchored;

static STYLED_STACK_BEGIN: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{}{}{}",
        style("[").dim(),
        style("Stack Begin").blue(),
        style("]").dim()
    )
});

static STYLED_STACK_END: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{}{}{}",
        style("[").dim(),
        style("Stack End").blue(),
        style("]").dim()
    )
});

// NOTE: We indent using 4 spaces instead of tabs since
// these errors are most likely to be displayed in a terminal
// or some kind of live output - and tabs don't work well there
const STACK_TRACE_INDENT: &str = "    ";

/**
    Error components parsed from a [`LuaError`].

    Can be used to display a human-friendly error message
    and stack trace, in the following Roblox-inspired format:

    ```plaintext
    Error message
    [Stack Begin]
        Stack trace line
        Stack trace line
        Stack trace line
    [Stack End]
    ```
*/
#[derive(Debug, Default, Clone)]
pub struct ErrorComponents {
    messages: Vec<String>,
    trace: Option<StackTrace>,
}

impl ErrorComponents {
    /**
        Returns the error messages.
    */
    #[must_use]
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    /**
        Returns the stack trace, if it exists.
    */
    #[must_use]
    pub fn trace(&self) -> Option<&StackTrace> {
        self.trace.as_ref()
    }

    /**
        Returns `true` if the error has a non-empty stack trace.

        Note that a trace may still *exist*, but it may be empty.
    */
    #[must_use]
    pub fn has_trace(&self) -> bool {
        self.trace
            .as_ref()
            .is_some_and(|trace| !trace.lines().is_empty())
    }
}

impl fmt::Display for ErrorComponents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Join lines with `\n` and emit no trailing newline: callers
        // print with `eprintln!`, and a trailing newline here would
        // surface as a stray blank line after every error.
        let mut first = true;
        for message in self.messages() {
            if !first {
                writeln!(f)?;
            }
            first = false;
            f.write_str(message)?;
        }
        if let Some(trace) = self
            .trace
            .as_ref()
            .filter(|trace| !trace.lines().is_empty())
        {
            if !first {
                writeln!(f)?;
            }
            f.write_str(&*STYLED_STACK_BEGIN)?;
            f.write_char('\n')?;
            for line in trace.lines() {
                writeln!(f, "{STACK_TRACE_INDENT}{line}")?;
            }
            f.write_str(&*STYLED_STACK_END)?;
        }
        Ok(())
    }
}

impl From<LuaError> for ErrorComponents {
    fn from(error: LuaError) -> Self {
        fn lua_error_message(e: &LuaError) -> String {
            if let LuaError::RuntimeError(s) = e {
                s.clone()
            } else {
                e.to_string()
            }
        }

        fn lua_stack_trace(source: &str) -> Option<StackTrace> {
            // FUTURE: Preserve a parsing error here somehow?
            // Maybe we can emit parsing errors using tracing?
            StackTrace::from_str(source).ok()
        }

        // Extract any additional "context" messages before the actual error(s)
        // The Arc is necessary here because mlua wraps all inner errors in an Arc
        #[allow(clippy::arc_with_non_send_sync)]
        let mut error = Arc::new(error);
        let mut messages = Vec::new();
        while let LuaError::WithContext {
            ref context,
            ref cause,
        } = *error
        {
            messages.push(context.clone());
            error = cause.clone();
        }

        // When nothing else holds the innermost error - the common case -
        // take it back out of the Arc so its message and traceback strings
        // move instead of being cloned.
        let error = Arc::try_unwrap(error).unwrap_or_else(|error| (*error).clone());

        // We will then try to extract any stack trace
        let mut trace = match error {
            LuaError::CallbackError { traceback, cause } => {
                messages.push(lua_error_message(&cause));
                lua_stack_trace(&traceback)
            }
            LuaError::RuntimeError(mut s) => {
                // NOTE: Runtime errors may include tracebacks, but they're
                // joined with error messages, so we need to split them out
                if let Some((message, traceback)) = split_traceback(&s) {
                    let trace = lua_stack_trace(traceback);
                    // `message` is a prefix of `s`: keep it, drop the
                    // traceback half, with no copy of the whole string.
                    let keep = message.len();
                    s.truncate(keep);
                    messages.push(s);
                    trace
                } else {
                    messages.push(s);
                    None
                }
            }
            other => {
                messages.push(lua_error_message(&other));
                None
            }
        };

        // Sometimes, we can get duplicate stack trace lines that only
        // mention "[C]", without a function name or path, and these can
        // be safely ignored / removed if the following line has more info
        if let Some(trace) = &mut trace {
            let lines = trace.lines_mut();
            // Leading C frames without a name carry no information and
            // are never shown by Roblox. Keep at least one line when the
            // whole trace consists of nothing but such frames.
            let removable = lines
                .iter()
                .take(lines.len().saturating_sub(1))
                .take_while(|line| line.source().is_c() && line.is_empty())
                .count();
            lines.drain(..removable);
        }

        // Finally, we do some light postprocessing to remove duplicate
        // information, such as the location prefix in the error message.
        // Sol loads chunks with an `=`-prefixed name, so the prefix in
        // the raw message is the bare `path:line:` form; mlua chunk
        // names set from Rust instead appear as `[string "path"]:line:`.
        // Strip whichever form matches, in one step, so the location is
        // not printed twice (once in the message, once in the trace).
        if let Some(message) = messages.last_mut()
            && let Some(line) = trace
                .iter()
                .flat_map(StackTrace::lines)
                .find(|line| line.source().is_lua())
            && let Some(path) = line.path()
        {
            // One reused prefix buffer instead of a Vec of formatted
            // candidates - each candidate is tested, then cleared.
            let mut prefix = String::with_capacity(path.len() + 16);
            fn strip(message: &mut String, prefix: &str) -> bool {
                if let Some(rest) = message.strip_prefix(prefix) {
                    let keep = rest.trim_start();
                    let cut = message.len() - keep.len();
                    message.drain(..cut);
                    true
                } else {
                    false
                }
            }
            match line.line_number() {
                Some(num) => {
                    let _ = write!(prefix, "{path}:{num}:");
                    if !strip(message, &prefix) {
                        prefix.clear();
                        let _ = write!(prefix, "[string \"{path}\"]:{num}:");
                        strip(message, &prefix);
                    }
                }
                None => {
                    let _ = write!(prefix, "[string \"{path}\"]:");
                    strip(message, &prefix);
                }
            }
            // Legacy two-step form: `[string "path"]:` then `line:`.
            if let Some(num) = line.line_number() {
                prefix.clear();
                let _ = write!(prefix, "{num}:");
                if message.starts_with(&prefix) {
                    let cut = message.len() - message[prefix.len()..].trim_start().len();
                    message.drain(..cut);
                }
            }
        }

        ErrorComponents { messages, trace }
    }
}

impl From<Box<LuaError>> for ErrorComponents {
    fn from(value: Box<LuaError>) -> Self {
        Self::from(*value)
    }
}

/// Splits an error message from an appended traceback.
///
/// `luaL_traceback` appends `\nstack traceback:` after the message, so the
/// separator is newline-anchored and the last occurrence wins: the message
/// itself may contain the same text (for example an error raised with a
/// traceback string), while the appended traceback is always outermost.
fn split_traceback(s: &str) -> Option<(&str, &str)> {
    let mut start: Option<usize> = None;
    for marker in ["stack traceback:", "stacktrace:"] {
        if s.starts_with(marker) {
            start = Some(0);
        }
        if let Some(pos) = rfind_line_anchored(s, marker) {
            start = Some(start.map_or(pos, |prev| prev.max(pos)));
        }
    }
    let start = start?;
    Some((s[..start].trim_end(), &s[start..]))
}
