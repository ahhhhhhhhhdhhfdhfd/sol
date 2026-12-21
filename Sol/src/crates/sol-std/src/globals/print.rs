use std::{
    fmt::{self, Write as _},
    io::Write,
};

use mlua::prelude::*;

use sol_utils::fmt::write_number;

/**
    Largest magnitude for which an `Integer` value is written directly:
    every integer up to 2^53 is exactly representable as a double, so its
    shortest `tostring` digits are the integer's own digits. Above that the
    VM prints the shortest round-trip digits, which may differ from the
    exact integer (2^60 prints as `1152921504606847000`), so those fall
    back to the real `tostring`.
*/
const MAX_EXACT_INTEGER: i64 = 1 << 53;

/// Stack-backed line buffer for `print`/`warn`: short lines never touch
/// the heap, longer ones spill into a `String` exactly once.
struct LineBuf {
    inline: [u8; 128],
    len: usize,
    spill: Option<String>,
}

impl LineBuf {
    fn new() -> Self {
        Self {
            inline: [0; 128],
            len: 0,
            spill: None,
        }
    }

    fn push_str(&mut self, s: &str) {
        // Writing to the buffer can never fail.
        let _ = self.write_str(s);
    }

    fn as_bytes(&self) -> &[u8] {
        match &self.spill {
            Some(spill) => spill.as_bytes(),
            None => &self.inline[..self.len],
        }
    }
}

impl fmt::Write for LineBuf {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if let Some(spill) = &mut self.spill {
            spill.push_str(s);
            return Ok(());
        }
        let end = self.len + s.len();
        if end <= self.inline.len() {
            self.inline[self.len..end].copy_from_slice(s.as_bytes());
            self.len = end;
            return Ok(());
        }
        // Nothing inline yet: the spilled string starts at `s` itself.
        if self.len == 0 {
            self.spill = Some(String::from(s));
            return Ok(());
        }
        let mut spill = String::with_capacity(end + 64);
        spill.push_str(
            std::str::from_utf8(&self.inline[..self.len]).expect("buffer holds whole &str chunks"),
        );
        spill.push_str(s);
        self.spill = Some(spill);
        Ok(())
    }
}

/// Appends `value` exactly as the captured `tostring` would, without a VM
/// call for the primitive types (the common ones in `print`/`warn` lines).
fn write_value(tostring: &LuaFunction, value: LuaValue, out: &mut LineBuf) -> LuaResult<()> {
    match value {
        LuaValue::Nil => out.push_str("nil"),
        LuaValue::Boolean(true) => out.push_str("true"),
        LuaValue::Boolean(false) => out.push_str("false"),
        LuaValue::String(s) => match s.to_str() {
            Ok(st) => out.push_str(st.as_ref()),
            // Non-UTF-8 strings keep the previous behaviour of the
            // `tostring`-to-Rust-String conversion (an error).
            Err(_) => out.push_str(&tostring.call::<String>(LuaValue::String(s.clone()))?),
        },
        LuaValue::Integer(i) if (-MAX_EXACT_INTEGER..=MAX_EXACT_INTEGER).contains(&(i as i64)) => {
            let _ = write!(out, "{i}");
        }
        LuaValue::Number(n) => {
            // Same spelling as the VM (shortest round-trip digits, fixed
            // notation for decimal exponents in [-6, 20]); pinned against
            // `tostring` in the fmt number tests and R6_number_fmt_check.
            let _ = write_number(out, n);
        }
        other => {
            // Reference types (and out-of-range integers) go through the
            // captured `tostring`: `__tostring` metamethods and the VM's
            // pointer/exact-digit spellings live there.
            let s = tostring.call::<String>(other)?;
            out.push_str(&s);
        }
    }
    Ok(())
}

/**
    Writes arguments the way genuine Luau `print` does: each value is
    converted with `tostring` (honoring `__tostring`), values are joined
    with a single tab, and the line is terminated with `\n`.

    Every value is converted before anything is written, so a failing
    `__tostring` leaves the output untouched, exactly like building the
    whole line first. The line is assembled in one buffer and written with
    a single call; primitives are formatted in Rust instead of crossing
    into the VM for their `tostring`.
*/
pub(crate) fn write_args(
    tostring: &LuaFunction,
    args: LuaMultiValue,
    out: &mut impl Write,
) -> LuaResult<()> {
    // Single string argument - the most common `print` shape - needs no
    // conversion and no buffer at all. Valid UTF-8 only, so the byte output
    // stays identical to the previous tostring-based path.
    if args.len() == 1
        && let LuaValue::String(s) = &args[0]
        && s.to_str().is_ok()
    {
        out.write_all(&s.as_bytes())?;
        out.write_all(b"\n")?;
        return Ok(());
    }

    // Assemble the line in a stack buffer: a short print allocates
    // nothing, a long one spills into a String once.
    let mut line = LineBuf::new();
    for (i, value) in args.into_iter().enumerate() {
        if i > 0 {
            line.push_str("\t");
        }
        write_value(tostring, value, &mut line)?;
    }
    line.push_str("\n");
    out.write_all(line.as_bytes())?;
    Ok(())
}

pub fn create(lua: Lua) -> LuaResult<LuaValue> {
    // Capture the original `tostring` function so that a guest replacing
    // the global cannot change how `print` formats values.
    let tostring: LuaFunction = lua.globals().get("tostring")?;
    let f = lua.create_function(move |_: &Lua, args: LuaMultiValue| {
        let stdout = std::io::stdout();
        let mut stdout = stdout.lock();
        write_args(&tostring, args, &mut stdout)?;
        stdout.flush()?;
        Ok(())
    })?;
    f.into_lua(&lua)
}
