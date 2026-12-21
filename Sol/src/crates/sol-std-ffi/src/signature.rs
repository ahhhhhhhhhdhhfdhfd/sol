//! Parser for the compact C-like signature strings used by `Library:get`.
//!
//! A signature is one return code followed by a parenthesized, comma
//! separated argument list: `ret(arg, arg, ...)`. Whitespace between codes is
//! ignored. Codes are single characters, documented in `types.d.luau`.

use std::fmt;

/// Maximum number of arguments a signature can declare.
///
/// The invoker generates one typed call site per argument class and arity,
/// so this bound keeps the generated code small and predictable.
pub(crate) const MAX_ARGS: usize = 4;

/// A value passed to a native function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArgType {
    /// `i` - signed 32-bit integer.
    I32,
    /// `I` - unsigned 32-bit integer.
    U32,
    /// `l` - signed 64-bit integer.
    I64,
    /// `L` - unsigned 64-bit integer.
    U64,
    /// `f` - 32-bit float.
    F32,
    /// `d` - 64-bit float.
    F64,
    /// `p` - pointer.
    Ptr,
    /// `s` - NUL terminated C string.
    CStr,
}

impl ArgType {
    fn from_code(code: char) -> Result<Self, String> {
        Ok(match code {
            'i' => Self::I32,
            'I' => Self::U32,
            'l' => Self::I64,
            'L' => Self::U64,
            'f' => Self::F32,
            'd' => Self::F64,
            'p' => Self::Ptr,
            's' => Self::CStr,
            'v' => return Err("'v' is only valid as a return type".to_string()),
            other => {
                return Err(format!(
                    "unknown argument type code '{other}' (expected one of i, I, l, L, f, d, p, s)"
                ));
            }
        })
    }

    fn code(self) -> char {
        match self {
            Self::I32 => 'i',
            Self::U32 => 'I',
            Self::I64 => 'l',
            Self::U64 => 'L',
            Self::F32 => 'f',
            Self::F64 => 'd',
            Self::Ptr => 'p',
            Self::CStr => 's',
        }
    }
}

/// A value returned by a native function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetType {
    /// `v` - no return value.
    Void,
    /// `i` - signed 32-bit integer.
    I32,
    /// `I` - unsigned 32-bit integer.
    U32,
    /// `l` - signed 64-bit integer.
    I64,
    /// `L` - unsigned 64-bit integer.
    U64,
    /// `f` - 32-bit float.
    F32,
    /// `d` - 64-bit float.
    F64,
    /// `p` - pointer.
    Ptr,
    /// `s` - NUL terminated C string.
    CStr,
}

impl RetType {
    fn from_code(code: char) -> Result<Self, String> {
        Ok(match code {
            'v' => Self::Void,
            'i' => Self::I32,
            'I' => Self::U32,
            'l' => Self::I64,
            'L' => Self::U64,
            'f' => Self::F32,
            'd' => Self::F64,
            'p' => Self::Ptr,
            's' => Self::CStr,
            other => {
                return Err(format!(
                    "unknown return type code '{other}' (expected one of v, i, I, l, L, f, d, p, s)"
                ));
            }
        })
    }

    fn code(self) -> char {
        match self {
            Self::Void => 'v',
            Self::I32 => 'i',
            Self::U32 => 'I',
            Self::I64 => 'l',
            Self::U64 => 'L',
            Self::F32 => 'f',
            Self::F64 => 'd',
            Self::Ptr => 'p',
            Self::CStr => 's',
        }
    }

    /// The ABI class used to receive this value from a native function.
    pub(crate) fn class(self) -> RetClass {
        match self {
            Self::Void => RetClass::Void,
            Self::F32 => RetClass::F32,
            Self::F64 => RetClass::F64,
            Self::I32 | Self::U32 | Self::I64 | Self::U64 | Self::Ptr | Self::CStr => RetClass::Int,
        }
    }
}

/// ABI class of an argument.
///
/// Every integer-like type is passed in an integer register (or stack slot) as
/// a 64-bit value, so only the float width needs to be distinguished. This is
/// what keeps the number of generated call sites bounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArgClass {
    Int,
    F32,
    F64,
}

/// ABI class of a return value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetClass {
    Void,
    Int,
    F32,
    F64,
}

/// A parsed signature such as `i(i,i)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Signature {
    pub(crate) ret: RetType,
    pub(crate) args: Vec<ArgType>,
}

impl Signature {
    /// Parses a signature string, rejecting anything outside the documented
    /// alphabet or beyond [`MAX_ARGS`] arguments.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();

        let open = trimmed.find('(').ok_or_else(|| {
            format!("invalid signature '{trimmed}': expected '(' after the return type")
        })?;
        let close = trimmed
            .rfind(')')
            .ok_or_else(|| format!("invalid signature '{trimmed}': expected a closing ')'"))?;
        if close < open {
            return Err(format!(
                "invalid signature '{trimmed}': ')' must come after '('"
            ));
        }
        if !trimmed[close + 1..].trim().is_empty() {
            return Err(format!(
                "invalid signature '{trimmed}': unexpected text after ')'"
            ));
        }

        let ret = Self::parse_code(&trimmed[..open], "return type")?;
        let ret = RetType::from_code(ret)
            .map_err(|err| format!("invalid signature '{trimmed}': {err}"))?;

        let args_text = trimmed[open + 1..close].trim();
        let mut args = Vec::new();
        if !args_text.is_empty() {
            for part in args_text.split(',') {
                let code = Self::parse_code(part, "argument")?;
                args.push(
                    ArgType::from_code(code)
                        .map_err(|err| format!("invalid signature '{trimmed}': {err}"))?,
                );
            }
        }
        if args.len() > MAX_ARGS {
            return Err(format!(
                "invalid signature '{trimmed}': at most {MAX_ARGS} arguments are supported, got {}",
                args.len()
            ));
        }

        Ok(Self { ret, args })
    }

    fn parse_code(text: &str, what: &str) -> Result<char, String> {
        let text = text.trim();
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(code), None) => Ok(code),
            _ => Err(format!(
                "each {what} must be exactly one type code, got '{text}'"
            )),
        }
    }
}

impl fmt::Display for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.ret.code())?;
        for (index, arg) in self.args.iter().enumerate() {
            if index > 0 {
                write!(f, ",")?;
            }
            write!(f, "{}", arg.code())?;
        }
        write!(f, ")")
    }
}

#[cfg(test)]
mod tests {
    use super::{ArgType, RetType, Signature};

    fn parse(text: &str) -> Signature {
        Signature::parse(text).unwrap_or_else(|err| panic!("'{text}' should parse: {err}"))
    }

    #[test]
    fn parses_the_documented_examples() {
        assert_eq!(
            parse("i(i,i)"),
            Signature {
                ret: RetType::I32,
                args: vec![ArgType::I32, ArgType::I32],
            }
        );
        assert_eq!(
            parse("d(d)"),
            Signature {
                ret: RetType::F64,
                args: vec![ArgType::F64],
            }
        );
        assert_eq!(
            parse("v()"),
            Signature {
                ret: RetType::Void,
                args: vec![],
            }
        );
        assert_eq!(
            parse("p(s)"),
            Signature {
                ret: RetType::Ptr,
                args: vec![ArgType::CStr],
            }
        );
        assert_eq!(
            parse("s(p)"),
            Signature {
                ret: RetType::CStr,
                args: vec![ArgType::Ptr],
            }
        );
    }

    #[test]
    fn ignores_whitespace() {
        assert_eq!(parse(" i ( i , I ) "), parse("i(i,I)"));
        assert_eq!(parse("v( )"), parse("v()"));
        assert_eq!(parse("v(\t)\n"), parse("v()"));
    }

    #[test]
    fn parses_every_return_code() {
        for (text, ret) in [
            ("v()", RetType::Void),
            ("i()", RetType::I32),
            ("I()", RetType::U32),
            ("l()", RetType::I64),
            ("L()", RetType::U64),
            ("f()", RetType::F32),
            ("d()", RetType::F64),
            ("p()", RetType::Ptr),
            ("s()", RetType::CStr),
        ] {
            assert_eq!(parse(text).ret, ret, "return code of '{text}'");
        }
    }

    #[test]
    fn parses_every_argument_code() {
        assert_eq!(
            parse("v(i,I,l,L)").args,
            vec![ArgType::I32, ArgType::U32, ArgType::I64, ArgType::U64]
        );
        assert_eq!(
            parse("v(f,d,p,s)").args,
            vec![ArgType::F32, ArgType::F64, ArgType::Ptr, ArgType::CStr]
        );
    }

    #[test]
    fn accepts_exactly_max_args() {
        assert_eq!(parse("v(i,I,l,L)").args.len(), super::MAX_ARGS);
    }

    #[test]
    fn rejects_unknown_codes() {
        for text in ["x()", "i(x)", "i(ix)", "v(v)", "i(v)"] {
            assert!(
                Signature::parse(text).is_err(),
                "'{text}' should be rejected"
            );
        }
    }

    #[test]
    fn rejects_malformed_signatures() {
        for text in [
            "", "i", "i(", "i)", "(i)", "()", "ii()", "i()junk", "i(i,,i)", "i(,i)", "i(i,)",
            "i((i))", "i( i i )",
        ] {
            assert!(
                Signature::parse(text).is_err(),
                "'{text}' should be rejected"
            );
        }
    }

    #[test]
    fn rejects_too_many_arguments() {
        let error = Signature::parse("v(i,i,i,i,i)").unwrap_err();
        assert!(error.contains("at most"), "unexpected error: {error}");
    }

    #[test]
    fn displays_canonically() {
        assert_eq!(parse(" i ( i , I ) ").to_string(), "i(i,I)");
        assert_eq!(parse("v()").to_string(), "v()");
    }
}
