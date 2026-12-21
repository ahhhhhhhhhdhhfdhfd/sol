//! A small package manager for Sol projects.
//!
//! The commands are exposed at the top level, mirroring `sol-custom-build`'s
//! `--init` / `--install` flags:
//!
//! - `sol init [dir]` - scaffold `sol.toml`, `src/main.luau` and `.gitignore`
//! - `sol install [name[@version]] [--registry URL]` - resolve and download
//!   dependencies into `sol_modules/`, recording them in `sol.lock`
//! - `sol remove <name>` - drop a dependency from `sol.toml`, `sol.lock` and
//!   `sol_modules/`
//! - `sol list-packages [--json]` - show what `sol.lock` pins
//!
//! # Registry protocol
//!
//! The registry index is a JSON document mapping package names to their
//! available versions:
//!
//! ```json
//! {
//!   "example": { "versions": { "1.0.0": "https://example.invalid/example-1.0.0.luau" } }
//! }
//! ```
//!
//! Version URLs may be absolute or relative to the registry base URL.
//! The default registry, `https://sol.packages.local/index.json`, is a
//! documented placeholder that does not resolve - pass `--registry` with a
//! real index (or its base URL) to install from somewhere.
//!
//! # On-disk layout
//!
//! Packages are plain Luau modules stored at
//! `sol_modules/<name>/<version>.luau`, and can be required with
//! `require("./sol_modules/<name>/<version>")` (the require resolver adds
//! the `.luau` extension itself; passing it explicitly is not supported).
//!
//! # Follow-up
//!
//! `require("@pkg/<name>")` resolution is intentionally not implemented
//! here: it needs a change in the require loader, which lives outside the
//! CLI package module. Until then, use the relative require above.

pub(crate) mod init;
pub(crate) mod install;
pub(crate) mod list_packages;
pub(crate) mod lockfile;
pub(crate) mod manifest;
pub(crate) mod registry;
pub(crate) mod remove;
pub(crate) mod sha256;

pub use self::{
    init::InitCommand, install::InstallCommand, list_packages::ListPackagesCommand,
    remove::RemoveCommand,
};

use anyhow::{Result, bail};

/// Directory, relative to the project root, that installed modules live in.
pub const MODULES_DIR: &str = "sol_modules";

/// Rejects names that could escape `sol_modules/` when used as a directory.
///
/// Registry indexes are just JSON fetched from the network, so a package
/// name such as `../evil` must never become a filesystem path.
pub fn validate_package_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));

    if valid {
        Ok(())
    } else {
        bail!(
            "Invalid package name `{name}`: use letters, digits, `-`, `_` or `.` \
            (scoped names such as `@scope/name` are not supported yet)"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_simple_package_names() {
        for name in ["foo", "foo-bar", "foo_bar", "foo.bar", "Foo123"] {
            assert!(validate_package_name(name).is_ok(), "{name} should be valid");
        }
    }

    #[test]
    fn rejects_names_that_could_escape_the_modules_directory() {
        for name in ["", ".", "..", "../evil", "a/b", "a\\b", ".hidden", "@scope/name"] {
            assert!(
                validate_package_name(name).is_err(),
                "{name} should be rejected"
            );
        }
    }
}
