use std::{
    collections::HashSet,
    sync::{Arc, LazyLock},
};

use console::{colors_enabled as get_colors_enabled, set_colors_enabled};
use mlua::prelude::*;
use parking_lot::ReentrantMutex;

mod basic;
mod config;
mod metamethods;
mod recursive;
mod style;

use self::recursive::write_value_recursive;

pub use self::basic::write_number;
pub use self::config::ValueFormatConfig;

// NOTE: Since the setting for colors being enabled is global,
// and these functions may be called in parallel, we use this global
// lock to make sure that we don't mess up the colors for other threads.
static COLORS_LOCK: LazyLock<Arc<ReentrantMutex<()>>> =
    LazyLock::new(|| Arc::new(ReentrantMutex::new(())));

/**
    Formats a Lua value into a pretty string using the given config.
*/
#[must_use]
#[allow(clippy::missing_panics_doc)]
pub fn pretty_format_value(value: &LuaValue, config: &ValueFormatConfig) -> String {
    let _guard = COLORS_LOCK.lock();

    let were_colors_enabled = get_colors_enabled();
    set_colors_enabled(were_colors_enabled && config.colors_enabled);

    let mut visited = HashSet::new();
    let mut out = String::new();
    let res = write_value_recursive(&mut out, value, config, &mut visited, 0);

    set_colors_enabled(were_colors_enabled);
    res.expect("using fmt for writing into strings should never fail");
    out
}

/**
    Formats a Lua multi-value into a pretty string using the given config.

    Each value will be separated by a space.
*/
#[must_use]
#[allow(clippy::missing_panics_doc)]
pub fn pretty_format_multi_value(values: &LuaMultiValue, config: &ValueFormatConfig) -> String {
    let _guard = COLORS_LOCK.lock();

    let were_colors_enabled = get_colors_enabled();
    set_colors_enabled(were_colors_enabled && config.colors_enabled);

    // One output buffer for all values; each formatted value is written
    // straight into it with its separator instead of collecting a Vec of
    // intermediate strings and joining it.
    // Most multi-values are primitives; the set allocates only once a
    // table is actually visited.
    let mut visited = HashSet::new();
    let mut out = String::new();
    let mut res = Ok(());
    for (i, value) in values.into_iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if let Err(err) = write_value_recursive(&mut out, value, config, &mut visited, 0) {
            res = Err(err);
            break;
        }
    }

    set_colors_enabled(were_colors_enabled);
    res.expect("using fmt for writing into strings should never fail");
    out
}
