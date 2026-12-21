use std::sync::OnceLock;

use mlua::prelude::*;
use semver::Version;

/// The Luau version line (`0.x[.y]`), read once from the VM that asks for it.
/// Cached: every later call reuses it instead of touching the globals table.
static LUAU_VERSION: OnceLock<String> = OnceLock::new();

/**
    Returns a Sol version string, in the format `Sol x.y.z+luau`.

    The version string passed should be the version of the Sol runtime,
    obtained from `env!("CARGO_PKG_VERSION")` or a similar mechanism.

    `lua` is only read on the first call, to learn the Luau version from its
    `_VERSION` global - no separate VM is created for it.

    # Panics

    Panics if the version string is empty or contains invalid characters.
*/
#[must_use]
pub fn get_version_string(lua: &Lua, sol_version: impl AsRef<str>) -> String {
    let sol_version = sol_version.as_ref();

    assert!(!sol_version.is_empty(), "Sol version string is empty");
    let luau_version = LUAU_VERSION.get_or_init(|| read_luau_version(lua));
    match Version::parse(sol_version) {
        // The suffix names the Luau line explicitly: "luau0.748".
        Ok(semver) => format!("Sol {semver}+luau0.{luau_version}"),
        Err(e) => panic!("Sol version string is not valid semver: {e}"),
    }
}

fn read_luau_version(lua: &Lua) -> String {
    let luau_version_full = lua
        .globals()
        .get::<LuaString>("_VERSION")
        .expect("Missing _VERSION global")
        .to_str()
        .context("Invalid utf8 found in _VERSION global")
        .expect("Expected _VERSION global to be a string")
        .to_string();

    // Luau version is expected to be in the format "Luau 0.x" and sometimes "Luau 0.x.y"
    assert!(
        luau_version_full.starts_with("Luau 0."),
        "_VERSION global is formatted incorrectly\
        \nFound string '{luau_version_full}'"
    );
    let luau_version_noprefix = luau_version_full.strip_prefix("Luau 0.").unwrap().trim();

    // We make some guarantees about the format of the _VERSION global,
    // so make sure that the luau version also follows those rules.
    if luau_version_noprefix.is_empty() {
        panic!(
            "_VERSION global is missing version number\
            \nFound string '{luau_version_full}'"
        )
    } else if !luau_version_noprefix.chars().all(is_valid_version_char) {
        panic!(
            "_VERSION global contains invalid characters\
            \nFound string '{luau_version_full}'"
        )
    }

    luau_version_noprefix.to_string()
}

fn is_valid_version_char(c: char) -> bool {
    matches!(c, '0'..='9' | '.')
}
