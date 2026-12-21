use std::fmt::{self, Write as _};

use mlua::prelude::*;

use crate::fmt::ErrorComponents;

use super::{
    metamethods::{get_table_metavalues, get_userdata_metavalues},
    style::{
        COLOR_CYAN, COLOR_GREEN, COLOR_MAGENTA, COLOR_YELLOW, write_styled, write_styled_display,
    },
};

/**
    Appends a number formatted the way Luau's `tostring` does: shortest
    round-trip digits (as produced by Rust's `{:e}`), rendered in
    fixed notation for decimal exponents in `[-6, 20]` and in
    scientific notation (`1e+21`, `1e-07`) outside that range, with
    `nan`/`inf`/`-inf` spellings. Rust's plain `Display` differs on
    all of these (`NaN`, `0.0000001`, `1000000000000000000000`).

    Generic over the output so numbers can be written straight into a
    formatter (or any other sink) with no intermediate `String`.
*/
pub fn write_number<W: fmt::Write + ?Sized>(out: &mut W, n: f64) -> fmt::Result {
    if n.is_nan() {
        return out.write_str("nan");
    }
    if n.is_infinite() {
        return out.write_str(if n > 0.0 { "inf" } else { "-inf" });
    }
    if n == 0.0 {
        return out.write_str(if n.is_sign_negative() { "-0" } else { "0" });
    }

    // Whole numbers up to 2^53 are exactly representable, and their
    // shortest round-trip digits are the integer's own digits with a
    // decimal exponent of 0..=15 - inside the fixed-notation window - so
    // integer arithmetic renders them exactly like the float formatter
    // below would, without touching it.
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        let mut digits_buf = [0u8; 20];
        let mut start = digits_buf.len();
        let mut rest = n.abs() as u64;
        loop {
            start -= 1;
            digits_buf[start] = b'0' + (rest % 10) as u8;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        if n.is_sign_negative() {
            out.write_str("-")?;
        }
        let digits = std::str::from_utf8(&digits_buf[start..]).expect("ascii digits");
        return out.write_str(digits);
    }

    let sign = if n.is_sign_negative() { "-" } else { "" };
    // Shortest round-trip digits in scientific form, e.g. `1.5e-7`,
    // rendered into a stack buffer so formatting a number allocates nothing.
    let mut sci = StackStr::<40>::new();
    let _ = write!(sci, "{:e}", n.abs());
    let sci = sci.as_str();
    let (mantissa, exp_str) = sci.split_once('e').expect("scientific format");
    let exp: i32 = exp_str.parse().expect("exponent");

    let mut digit_buf = [0u8; 24];
    let mut digit_len = 0;
    for c in mantissa.bytes() {
        if c != b'.' {
            digit_buf[digit_len] = c;
            digit_len += 1;
        }
    }
    let digits = std::str::from_utf8(&digit_buf[..digit_len]).expect("ascii digits");

    out.write_str(sign)?;

    if !(-6..=20).contains(&exp) {
        out.write_str(&digits[..1])?;
        if digits.len() > 1 {
            out.write_char('.')?;
            out.write_str(&digits[1..])?;
        }
        return write!(out, "e{}{:02}", if exp < 0 { "-" } else { "+" }, exp.abs());
    }

    // Fixed notation: place the shortest digits around the point.
    if exp >= 0 {
        let int_len = (exp + 1) as usize;
        if int_len >= digits.len() {
            out.write_str(digits)?;
            for _ in 0..(int_len - digits.len()) {
                out.write_char('0')?;
            }
        } else {
            out.write_str(&digits[..int_len])?;
            out.write_char('.')?;
            out.write_str(&digits[int_len..])?;
        }
    } else {
        out.write_str("0.")?;
        for _ in 0..(-exp - 1) {
            out.write_char('0')?;
        }
        out.write_str(digits)?;
    }
    Ok(())
}

/// Fixed-capacity stack string used to format numbers without heap use.
struct StackStr<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackStr<N> {
    fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).expect("written from str")
    }
}

impl<const N: usize> fmt::Write for StackStr<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        if end > N {
            return Err(fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/**
    Whether the given string can be printed as a plain table key.

    A plain string key must:

    - Start with an alphabetic character.
    - Only contain alphanumeric characters and underscores.

    Takes `&str` (not `LuaValue`) so callers keep the string borrow guard
    alive in their own scope - mlua string access returns a guard, and the
    guard cannot outlive the function that created it.
*/
pub(crate) fn is_plain_string_key(s: &str) -> bool {
    // Byte-wise: every non-ASCII byte fails the alphanumeric test, so a
    // multi-byte character is rejected exactly like its decoded char.
    let bytes = s.as_bytes();
    match bytes.first() {
        Some(first) if first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// Appends a styled value straight into `out`, avoiding the per-value
/// intermediate `String` that a `format!`-based formatter would allocate.
pub(crate) fn write_value_styled(
    out: &mut String,
    value: &LuaValue,
    prefer_plain: bool,
) -> fmt::Result {
    match value {
        LuaValue::Nil => write_styled(out, &COLOR_YELLOW, "nil"),
        LuaValue::Boolean(true) => write_styled(out, &COLOR_YELLOW, "true"),
        LuaValue::Boolean(false) => write_styled(out, &COLOR_YELLOW, "false"),
        LuaValue::Number(n) => write_styled_display(out, &COLOR_CYAN, NumberDisplay(*n)),
        LuaValue::Integer(i) => write_styled_display(out, &COLOR_CYAN, i),
        LuaValue::String(s) if prefer_plain => {
            match s.to_str() {
                Ok(st) => out.push_str(st.as_ref()),
                Err(_) => out.push_str(&s.to_string_lossy()),
            }
            Ok(())
        }
        LuaValue::String(s) => write_styled_display(out, &COLOR_GREEN, QuotedDisplay(s)),
        LuaValue::Other(_) => write_styled(out, &COLOR_MAGENTA, "<unknown>"),
        LuaValue::Buffer(_) => write_styled(out, &COLOR_MAGENTA, "<buffer>"),
        // Genuine Luau `tostring` forms (host-pinned): vectors print
        // their components, reference types print `kind: 0xADDR` with a
        // full-width zero-padded address.
        LuaValue::Vector(v) => write_styled_display(
            out,
            &COLOR_MAGENTA,
            VectorDisplay {
                x: v.x(),
                y: v.y(),
                z: v.z(),
            },
        ),
        LuaValue::Thread(t) => write_styled_display(
            out,
            &COLOR_MAGENTA,
            PointerDisplay {
                kind: "thread",
                pointer: t.to_pointer() as usize,
            },
        ),
        LuaValue::Function(f) => write_styled_display(
            out,
            &COLOR_MAGENTA,
            PointerDisplay {
                kind: "function",
                pointer: f.to_pointer() as usize,
            },
        ),
        LuaValue::LightUserData(p) => write_styled_display(
            out,
            &COLOR_MAGENTA,
            PointerDisplay {
                kind: "userdata",
                pointer: p.0 as usize,
            },
        ),
        LuaValue::UserData(u) => {
            let meta = get_userdata_metavalues(u);
            write_styled_display(
                out,
                &COLOR_MAGENTA,
                ValueLabel {
                    fallback: "userdata",
                    typename: meta.typename.as_deref(),
                    tostringed: meta.tostringed.as_deref(),
                },
            )
        }
        LuaValue::Table(t) => {
            let meta = get_table_metavalues(t);
            write_styled_display(
                out,
                &COLOR_MAGENTA,
                ValueLabel {
                    fallback: "table",
                    typename: meta.typename.as_deref(),
                    tostringed: meta.tostringed.as_deref(),
                },
            )
        }
        LuaValue::Error(e) => write_styled_display(out, &COLOR_MAGENTA, ErrorDisplay(e)),
    }
}

/// `Display` adapter for a number in Luau `tostring` spelling.
struct NumberDisplay(f64);

impl fmt::Display for NumberDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_number(f, self.0)
    }
}

/// `Display` adapter for a vector in Luau `tostring` spelling.
struct VectorDisplay {
    x: f32,
    y: f32,
    z: f32,
}

impl fmt::Display for VectorDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_number(f, f64::from(self.x))?;
        f.write_str(", ")?;
        write_number(f, f64::from(self.y))?;
        f.write_str(", ")?;
        write_number(f, f64::from(self.z))
    }
}

/// `Display` adapter for the `kind: 0xADDR` form Luau uses for reference
/// values, with the full zero-padded pointer width.
struct PointerDisplay {
    kind: &'static str,
    pointer: usize,
}

impl fmt::Display for PointerDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Hand-rolled hex: the pointer is fully zero-padded, and `write!`
        // with a dynamic width costs more than formatting it here.
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let width = (usize::BITS / 4) as usize;
        let mut buf = [b'0'; 2 + 16];
        buf[1] = b'x';
        let mut value = self.pointer;
        for slot in buf[2..2 + width].iter_mut().rev() {
            *slot = HEX[(value & 0xf) as usize];
            value >>= 4;
        }
        f.write_str(self.kind)?;
        f.write_str(": ")?;
        f.write_str(std::str::from_utf8(&buf[..2 + width]).expect("ascii hex"))
    }
}

/// `Display` adapter for the `<type(...)>` label of a table or userdata.
pub(crate) struct ValueLabel<'a> {
    pub fallback: &'static str,
    pub typename: Option<&'a str>,
    pub tostringed: Option<&'a str>,
}

impl fmt::Display for ValueLabel<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<")?;
        match (self.typename, self.tostringed) {
            (Some(typename), Some(tostringed)) => {
                f.write_str(typename)?;
                f.write_str("(")?;
                f.write_str(tostringed)?;
                f.write_str(")")?;
            }
            (Some(typename), None) => f.write_str(typename)?,
            (None, Some(tostringed)) => f.write_str(tostringed)?,
            (None, None) => f.write_str(self.fallback)?,
        }
        f.write_str(">")
    }
}

/// `Display` adapter for an error value, formatted with its components.
struct ErrorDisplay<'a>(&'a LuaError);

impl fmt::Display for ErrorDisplay<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<LuaError(\n{})>", ErrorComponents::from(self.0.clone()))
    }
}

/// `Display` adapter for a quoted, escaped string.
struct QuotedDisplay<'a>(&'a LuaString);

impl fmt::Display for QuotedDisplay<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_char('"')?;
        match self.0.to_str() {
            Ok(st) => write_escaped(f, st.as_ref())?,
            Err(_) => write_escaped(f, &self.0.to_string_lossy())?,
        }
        f.write_char('"')
    }
}

#[cfg(test)]
mod tests {
    use super::{write_escaped, write_number};

    fn escape_string(s: &str) -> String {
        let mut out = String::new();
        write_escaped(&mut out, s).expect("using fmt for writing into strings should never fail");
        out
    }

    fn format_number(n: f64) -> String {
        let mut out = String::new();
        write_number(&mut out, n).expect("using fmt for writing into strings should never fail");
        out
    }

    #[test]
    fn string_escaping_is_unambiguous() {
        // A literal backslash must not read as the start of an escape.
        assert_eq!(escape_string(r"a\b"), r"a\\b");
        assert_eq!(escape_string("a\\nb"), r"a\\nb");
        assert_eq!(escape_string("a\"b"), r#"a\"b"#);
        assert_eq!(escape_string("a\tb"), r"a\tb");
        assert_eq!(escape_string("a\rb"), r"a\rb");
        assert_eq!(escape_string("a\nb"), r"a\nb");
    }

    #[test]
    fn luau_number_spellings() {
        // Pinned against stock luau.exe `tostring` output.
        let cases: &[(f64, &str)] = &[
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (0.0, "0"),
            (-0.0, "-0"),
            (1.0, "1"),
            (1.5, "1.5"),
            (100.0, "100"),
            (1e14, "100000000000000"),
            (1e15, "1000000000000000"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (1e-4, "0.0001"),
            (1e-5, "0.00001"),
            (1e-6, "0.000001"),
            (1e-7, "1e-07"),
            (1e-10, "1e-10"),
            (0.000123, "0.000123"),
            (0.1 + 0.2, "0.30000000000000004"),
            (123_456_789.123_456_789, "123456789.12345679"),
            (9_223_372_036_854_776_000.0, "9223372036854776000"),
            (f64::MIN_POSITIVE, "2.2250738585072014e-308"),
        ];
        for (input, want) in cases {
            assert_eq!(format_number(*input), *want, "input={input:e}");
        }
    }
}

/// Appends `s` with the same escapes that string formatting uses, scanning
/// bytes instead of chars - every escape is a single ASCII byte, which a
/// UTF-8 sequence never contains, so each split point is a char boundary.
/// Runs of ordinary characters are copied in bulk.
fn write_escaped<W: fmt::Write + ?Sized>(out: &mut W, s: &str) -> fmt::Result {
    let mut plain_start = 0;
    for (i, b) in s.bytes().enumerate() {
        let escaped = match b {
            b'\\' => r"\\",
            b'"' => r#"\""#,
            b'\t' => r"\t",
            b'\r' => r"\r",
            b'\n' => r"\n",
            _ => continue,
        };
        if plain_start < i {
            out.write_str(&s[plain_start..i])?;
        }
        out.write_str(escaped)?;
        plain_start = i + 1;
    }
    if plain_start < s.len() {
        out.write_str(&s[plain_start..])?;
    }
    Ok(())
}
