use std::str::FromStr;

use mlua::prelude::*;

const ESCAPE_SEQ_RESET: &str = "\x1b[0m";

/**
    A color kind supported by the `stdio` standard library.
*/
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorKind {
    Reset,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
}

impl ColorKind {
    pub const ALL: [Self; 9] = [
        Self::Reset,
        Self::Black,
        Self::Red,
        Self::Green,
        Self::Yellow,
        Self::Blue,
        Self::Magenta,
        Self::Cyan,
        Self::White,
    ];

    /**
        Returns the human-friendly name of this color kind.
    */
    pub fn name(self) -> &'static str {
        match self {
            Self::Reset => "reset",
            Self::Black => "black",
            Self::Red => "red",
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Blue => "blue",
            Self::Magenta => "magenta",
            Self::Cyan => "cyan",
            Self::White => "white",
        }
    }

    /**
        Returns the ANSI escape sequence for the color kind.
    */
    pub fn ansi_escape_sequence(self) -> &'static str {
        match self {
            Self::Reset => ESCAPE_SEQ_RESET,
            Self::Black => "\x1b[30m",
            Self::Red => "\x1b[31m",
            Self::Green => "\x1b[32m",
            Self::Yellow => "\x1b[33m",
            Self::Blue => "\x1b[34m",
            Self::Magenta => "\x1b[35m",
            Self::Cyan => "\x1b[36m",
            Self::White => "\x1b[37m",
        }
    }
}

impl FromStr for ColorKind {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "reset" => Self::Reset,
            "black" => Self::Black,
            "red" => Self::Red,
            "green" => Self::Green,
            "yellow" => Self::Yellow,
            "blue" => Self::Blue,
            // NOTE: Previous versions of Sol had this color as "purple" instead
            // of "magenta", so we keep this here for backwards compatibility.
            "magenta" | "purple" => Self::Magenta,
            "cyan" => Self::Cyan,
            "white" => Self::White,
            _ => return Err(()),
        })
    }
}

impl FromLua for ColorKind {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        if let LuaValue::String(s) = value {
            let s = s.to_str()?;
            match s.parse() {
                Ok(color) => Ok(color),
                Err(()) => Err(LuaError::FromLuaConversionError {
                    from: "string",
                    to: "ColorKind".to_string(),
                    message: Some(format!(
                        "Invalid color kind '{s}'\nValid kinds are: {}",
                        Self::ALL
                            .iter()
                            .map(|kind| kind.name())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                }),
            }
        } else {
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "ColorKind".to_string(),
                message: None,
            })
        }
    }
}

/**
    A style kind supported by the `stdio` standard library.
*/
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleKind {
    Reset,
    Bold,
    Dim,
}

impl StyleKind {
    pub const ALL: [Self; 3] = [Self::Reset, Self::Bold, Self::Dim];

    /**
        Returns the human-friendly name for this style kind.
    */
    pub fn name(self) -> &'static str {
        match self {
            Self::Reset => "reset",
            Self::Bold => "bold",
            Self::Dim => "dim",
        }
    }

    /**
        Returns the ANSI escape sequence for this style kind.
    */
    pub fn ansi_escape_sequence(self) -> &'static str {
        match self {
            Self::Reset => ESCAPE_SEQ_RESET,
            Self::Bold => "\x1b[1m",
            Self::Dim => "\x1b[2m",
        }
    }
}

impl FromStr for StyleKind {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "reset" => Self::Reset,
            "bold" => Self::Bold,
            "dim" => Self::Dim,
            _ => return Err(()),
        })
    }
}

impl FromLua for StyleKind {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        if let LuaValue::String(s) = value {
            let s = s.to_str()?;
            match s.parse() {
                Ok(style) => Ok(style),
                Err(()) => Err(LuaError::FromLuaConversionError {
                    from: "string",
                    to: "StyleKind".to_string(),
                    message: Some(format!(
                        "Invalid style kind '{s}'\nValid kinds are: {}",
                        Self::ALL
                            .iter()
                            .map(|kind| kind.name())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                }),
            }
        } else {
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "StyleKind".to_string(),
                message: None,
            })
        }
    }
}

/**
    Removes ANSI escape sequences from the given string.

    Handles CSI sequences (colors, styles, cursor movement), OSC sequences
    (titles, hyperlinks), and the DCS/SOS/PM/APC string families. Every byte
    that is not part of an escape sequence is kept as-is, so multi-byte
    UTF-8 text passes through unchanged.
*/
pub fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != 0x1b {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        // Lone trailing ESC carries no text, drop it.
        if i + 1 >= bytes.len() {
            break;
        }
        match bytes[i + 1] {
            // CSI: parameters/intermediates, then a final byte 0x40..=0x7e
            b'[' => {
                let mut j = i + 2;
                while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                    j += 1;
                }
                i = if j < bytes.len() { j + 1 } else { bytes.len() };
            }
            // OSC / DCS / SOS / PM / APC: terminated by BEL or ST (ESC \)
            b']' | b'P' | b'X' | b'^' | b'_' => {
                let mut j = i + 2;
                while j < bytes.len() {
                    if bytes[j] == 0x07 {
                        j += 1;
                        break;
                    }
                    if bytes[j] == 0x1b && j + 1 < bytes.len() && bytes[j + 1] == b'\\' {
                        j += 2;
                        break;
                    }
                    j += 1;
                }
                i = j;
            }
            // Any other escape: intermediates 0x20..=0x2f, then one final byte
            _ => {
                let mut j = i + 1;
                while j < bytes.len() && (0x20..=0x2f).contains(&bytes[j]) {
                    j += 1;
                }
                if j < bytes.len() {
                    j += 1;
                }
                i = j;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_ansi_removes_color_and_style() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m"), "red");
        assert_eq!(strip_ansi("\x1b[1;31mbold red\x1b[0m!"), "bold red!");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn strip_ansi_removes_osc() {
        assert_eq!(strip_ansi("\x1b]0;title\x07text"), "text");
        assert_eq!(
            strip_ansi("\x1b]8;;http://example.com\x1b\\link\x1b]8;;\x1b\\"),
            "link"
        );
    }

    #[test]
    fn strip_ansi_keeps_utf8() {
        let text = "héllo wörld ✂";
        assert_eq!(strip_ansi(text), text);
    }

    #[test]
    fn strip_ansi_drops_unterminated_sequence() {
        assert_eq!(strip_ansi("abc\x1b[31"), "abc");
        assert_eq!(strip_ansi("abc\x1b"), "abc");
    }
}
