use std::{
    error::Error,
    fmt::{Debug, Display, Formatter, Result as FmtResult},
    io::IsTerminal,
};

use mlua::prelude::*;

use sol_utils::fmt::ErrorComponents;

pub type RuntimeResult<T, E = RuntimeError> = Result<T, E>;

/**
    An opaque error type for formatted lua errors.
*/
#[derive(Debug, Clone)]
pub struct RuntimeError {
    error: LuaError,
    disable_colors: bool,
}

impl RuntimeError {
    /**
        Enables colorization of the error message when formatted using the [`Display`] trait.

        Colorization is enabled by default.
    */
    #[must_use]
    #[doc(hidden)]
    pub fn enable_colors(mut self) -> Self {
        self.disable_colors = false;
        self
    }

    /**
        Disables colorization of the error message when formatted using the [`Display`] trait.

        Colorization is enabled by default.
    */
    #[must_use]
    #[doc(hidden)]
    pub fn disable_colors(mut self) -> Self {
        self.disable_colors = true;
        self
    }

    /**
        Returns `true` if the error can likely be fixed by appending more input to the source code.

        See [`mlua::Error::SyntaxError`] for more information.
    */
    #[must_use]
    pub fn is_incomplete_input(&self) -> bool {
        matches!(
            self.error,
            LuaError::SyntaxError {
                incomplete_input: true,
                ..
            }
        )
    }
}

impl From<LuaError> for RuntimeError {
    fn from(value: LuaError) -> Self {
        Self {
            error: value,
            disable_colors: false,
        }
    }
}

impl From<&LuaError> for RuntimeError {
    fn from(value: &LuaError) -> Self {
        Self {
            error: value.clone(),
            disable_colors: false,
        }
    }
}

impl Display for RuntimeError {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let mut text = ErrorComponents::from(self.error.clone()).to_string();
        // `console` decides colors from stdout's tty; errors go to
        // stderr, so scrub ANSI whenever stderr is not a terminal
        // (piped/captured output must never carry escape sequences).
        if self.disable_colors || !std::io::stderr().is_terminal() {
            text = strip_ansi_escapes(&text);
        }
        // Callers print with `eprintln!`; drop a single trailing
        // newline so errors are not followed by a stray blank line,
        // without eating newlines that belong to the message itself.
        f.write_str(text.strip_suffix('\n').unwrap_or(&text))
    }
}

fn strip_ansi_escapes(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            // CSI sequence: parameter/intermediate bytes until a final
            // byte in the range `@`..=`~`.
            for next in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&next) {
                    break;
                }
            }
        } else {
            stripped.push(c);
        }
    }
    stripped
}

impl Error for RuntimeError {
    fn cause(&self) -> Option<&dyn Error> {
        Some(&self.error)
    }
}
