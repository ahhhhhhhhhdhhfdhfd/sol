use std::{fmt, fmt::Write as _, sync::LazyLock};

use console::{Style, colors_enabled};

pub static COLOR_GREEN: LazyLock<Style> = LazyLock::new(|| Style::new().green());
pub static COLOR_YELLOW: LazyLock<Style> = LazyLock::new(|| Style::new().yellow());
pub static COLOR_MAGENTA: LazyLock<Style> = LazyLock::new(|| Style::new().magenta());
pub static COLOR_CYAN: LazyLock<Style> = LazyLock::new(|| Style::new().cyan());

pub static STYLE_DIM: LazyLock<Style> = LazyLock::new(|| Style::new().dim());

/// Appends `text` wrapped in `style`'s escape sequences when colors are
/// enabled, and as plain text otherwise.
///
/// The plain case - every non-tty format - skips the `fmt` machinery and
/// appends to the buffer directly, which is the whole reason to prefer this
/// over `apply_to` at hot call sites.
pub fn write_styled(out: &mut String, style: &Style, text: &str) -> fmt::Result {
    if colors_enabled() {
        write!(out, "{}", style.apply_to(text))
    } else {
        out.push_str(text);
        Ok(())
    }
}

/// Appends a `Display` payload wrapped in `style`'s escape sequences when
/// colors are enabled, and bare otherwise.
pub fn write_styled_display(
    out: &mut String,
    style: &Style,
    value: impl fmt::Display,
) -> fmt::Result {
    if colors_enabled() {
        write!(out, "{}", style.apply_to(value))
    } else {
        write!(out, "{value}")
    }
}
