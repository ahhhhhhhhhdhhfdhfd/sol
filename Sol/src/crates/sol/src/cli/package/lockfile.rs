//! `sol.lock` - the JSON lockfile pinning installed packages.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Name of the lockfile at the project root.
pub const LOCKFILE_FILE: &str = "sol.lock";
/// Current lockfile format version.
pub const LOCK_FORMAT_VERSION: u32 = 1;

fn default_version() -> u32 {
    LOCK_FORMAT_VERSION
}

/// Everything `sol install` pinned, keyed by package name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lockfile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub packages: BTreeMap<String, LockedPackage>,
}

impl Default for Lockfile {
    fn default() -> Self {
        Self {
            version: LOCK_FORMAT_VERSION,
            packages: BTreeMap::new(),
        }
    }
}

/// One pinned package: where it came from and what was downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedPackage {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

impl Lockfile {
    /// Parses a lockfile, tolerating a missing `version` field.
    pub fn parse(contents: &str) -> Result<Self> {
        serde_json::from_str(contents)
            .context("Failed to parse sol.lock (expected the JSON lockfile written by `sol install`)")
    }

    /// Serializes the lockfile deterministically (packages are sorted).
    pub fn render(&self) -> Result<String> {
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        Ok(json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Lockfile {
        let mut lock = Lockfile::default();
        lock.packages.insert(
            String::from("zeta"),
            LockedPackage {
                version: String::from("2.0.0"),
                url: String::from("https://example.invalid/zeta-2.0.0.luau"),
                sha256: String::from("ffff"),
                size: 20,
            },
        );
        lock.packages.insert(
            String::from("alpha"),
            LockedPackage {
                version: String::from("1.0.0"),
                url: String::from("https://example.invalid/alpha-1.0.0.luau"),
                sha256: String::from("0000"),
                size: 10,
            },
        );
        lock
    }

    #[test]
    fn round_trips_through_json() {
        let lock = sample();
        let rendered = lock.render().unwrap();
        assert_eq!(Lockfile::parse(&rendered).unwrap(), lock);
    }

    #[test]
    fn renders_packages_sorted_by_name() {
        let rendered = sample().render().unwrap();
        let alpha = rendered.find("\"alpha\"").unwrap();
        let zeta = rendered.find("\"zeta\"").unwrap();
        assert!(alpha < zeta, "packages should be sorted:\n{rendered}");
    }

    #[test]
    fn empty_lockfile_parses_defaults() {
        let lock = Lockfile::parse("{}").unwrap();
        assert_eq!(lock, Lockfile::default());
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(Lockfile::parse("not json").is_err());
    }
}
