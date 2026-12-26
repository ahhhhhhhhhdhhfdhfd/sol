#![allow(clippy::cargo_common_metadata)]

mod roblox_fflags;
mod table_builder;
mod version_string;

pub mod fmt;
pub mod path;
pub mod process;

pub use self::roblox_fflags::apply_roblox_fflags;
pub use self::table_builder::TableBuilder;
pub use self::version_string::get_version_string;

/// Keep the shebang's newline so diagnostics still refer to the original file.
pub fn script_source(bytes: &[u8]) -> &[u8] {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if bytes.starts_with(b"#!") {
        let end = bytes
            .iter()
            .position(|&c| c == b'\n')
            .unwrap_or(bytes.len());
        &bytes[end..]
    } else {
        bytes
    }
}
