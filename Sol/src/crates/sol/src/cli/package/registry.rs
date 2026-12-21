//! Registry index fetching, version selection and package downloads.
//!
//! The index is a JSON document mapping package names to their versions:
//!
//! ```json
//! {
//!   "example": { "versions": { "1.0.0": "https://example.invalid/example-1.0.0.luau" } }
//! }
//! ```
//!
//! Version URLs may be absolute or relative to the registry base URL.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use thiserror::Error;

/// Placeholder registry - it does not resolve. Documented in the CLI help.
pub const DEFAULT_REGISTRY: &str = "https://sol.packages.local/index.json";

/// Errors from talking to a package registry.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RegistryError {
    #[error("Invalid registry URL `{url}`: {message}")]
    InvalidUrl { url: String, message: String },
    #[error("Failed to reach registry `{url}`: {message}")]
    Unreachable { url: String, message: String },
    #[error("Registry `{url}` returned HTTP {status}")]
    HttpStatus { url: String, status: u16 },
    #[error("Failed to parse the package index from `{url}`: {message}")]
    Index { url: String, message: String },
    #[error("Package '{name}' has no version matching '{requirement}' (available: {available})")]
    VersionNotFound {
        name: String,
        requirement: String,
        available: String,
    },
}

/// The parsed registry index.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PackageIndex(BTreeMap<String, IndexPackage>);

/// One package entry in the index.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct IndexPackage {
    #[serde(default)]
    pub versions: BTreeMap<String, String>,
}

impl PackageIndex {
    /// Parses an index document, attributing errors to `url`.
    pub fn parse(contents: &[u8], url: &str) -> Result<Self, RegistryError> {
        serde_json::from_slice(contents).map_err(|error| RegistryError::Index {
            url: url.to_string(),
            message: error.to_string(),
        })
    }

    /// Looks up a package by name.
    pub fn package(&self, name: &str) -> Option<&IndexPackage> {
        self.0.get(name)
    }
}

/// Returns the full index URL for a `--registry` value.
///
/// A value ending in `.json` is used as-is; anything else is treated as the
/// registry base URL and `/index.json` is appended.
pub fn index_url(registry: &str) -> String {
    let registry = registry.trim_end_matches('/');
    if registry.ends_with(".json") {
        registry.to_string()
    } else {
        format!("{registry}/index.json")
    }
}

/// Returns the base URL that relative package URLs resolve against.
pub fn registry_base(registry: &str) -> String {
    let registry = registry.trim_end_matches('/');
    match registry.strip_suffix("index.json") {
        Some(base) => base.trim_end_matches('/').to_string(),
        None => registry.to_string(),
    }
}

/// Resolves a package URL from the index against the registry base.
pub fn resolve_package_url(base: &str, url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else {
        format!("{}/{}", base.trim_end_matches('/'), url.trim_start_matches('/'))
    }
}

/// Ordering key for version strings: numeric dot segments, best effort.
///
/// This is deliberately not full semver - enough to pick the newest version
/// out of an index (e.g. `1.10.0` > `1.9.0`) and documented as approximate.
pub fn version_sort_key(version: &str) -> Vec<u64> {
    version
        .split(['.', '-', '+'])
        .map(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        })
        .collect()
}

/// Picks a version for `requirement` (`*`/`latest`/empty means newest).
pub fn select_version(
    name: &str,
    package: &IndexPackage,
    requirement: &str,
) -> Result<(String, String), RegistryError> {
    let requirement = requirement.trim();
    let newest = package
        .versions
        .iter()
        .max_by(|left, right| version_sort_key(left.0).cmp(&version_sort_key(right.0)));
    let wants_latest = requirement.is_empty() || requirement == "*" || requirement == "latest";

    if wants_latest && let Some((version, url)) = newest {
        return Ok((version.clone(), url.clone()));
    }
    if !wants_latest && let Some(url) = package.versions.get(requirement) {
        return Ok((requirement.to_string(), url.clone()));
    }

    Err(RegistryError::VersionNotFound {
        name: name.to_string(),
        requirement: requirement.to_string(),
        available: if package.versions.is_empty() {
            String::from("none")
        } else {
            package
                .versions
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        },
    })
}

/// Fetches and parses the index, returning its URL and contents.
pub async fn fetch_index(registry: &str) -> Result<(String, PackageIndex), RegistryError> {
    let url = index_url(registry);
    let bytes = fetch_bytes(&url).await?;
    let index = PackageIndex::parse(&bytes, &url)?;
    Ok((url, index))
}

/// Downloads a package module from the registry.
pub async fn download(url: &str) -> Result<Vec<u8>, RegistryError> {
    fetch_bytes(url).await
}

/// Performs a GET request using the same `net` client the runtime uses.
async fn fetch_bytes(url: &str) -> Result<Vec<u8>, RegistryError> {
    let parsed = url.parse().map_err(|error| RegistryError::InvalidUrl {
        url: url.to_string(),
        message: format!("{error}"),
    })?;
    let headers = HashMap::from([(
        String::from("User-Agent"),
        format!("Sol/{} (package manager)", env!("CARGO_PKG_VERSION")),
    )]);

    let response = sol_std_net::fetch(parsed, None, Some(headers), None)
        .await
        .map_err(|message| RegistryError::Unreachable {
            url: url.to_string(),
            message,
        })?;

    if !response.status_ok() {
        return Err(RegistryError::HttpStatus {
            url: url.to_string(),
            status: response.status_code(),
        });
    }

    Ok(response.body().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(json: &str) -> PackageIndex {
        PackageIndex::parse(json.as_bytes(), "https://example.invalid/index.json").unwrap()
    }

    #[test]
    fn parses_index_entries() {
        let index = index(r#"{"foo": {"versions": {"1.0.0": "foo-1.0.0.luau"}}}"#);
        let package = index.package("foo").unwrap();
        assert_eq!(package.versions["1.0.0"], "foo-1.0.0.luau");
        assert!(index.package("missing").is_none());
    }

    #[test]
    fn rejects_invalid_index_json() {
        let error = PackageIndex::parse(b"nope", "https://example.invalid/index.json");
        assert!(matches!(error, Err(RegistryError::Index { .. })));
    }

    #[test]
    fn index_url_appends_index_json_only_to_base_urls() {
        assert_eq!(
            index_url("https://example.invalid"),
            "https://example.invalid/index.json"
        );
        assert_eq!(
            index_url("https://example.invalid/"),
            "https://example.invalid/index.json"
        );
        assert_eq!(
            index_url("https://example.invalid/custom.json"),
            "https://example.invalid/custom.json"
        );
    }

    #[test]
    fn registry_base_strips_the_index_file() {
        assert_eq!(
            registry_base("https://example.invalid/index.json"),
            "https://example.invalid"
        );
        assert_eq!(
            registry_base("https://example.invalid/sub/index.json"),
            "https://example.invalid/sub"
        );
        assert_eq!(
            registry_base("https://example.invalid"),
            "https://example.invalid"
        );
    }

    #[test]
    fn resolves_relative_and_absolute_package_urls() {
        let base = "https://example.invalid/pkg";
        assert_eq!(
            resolve_package_url(base, "foo-1.0.0.luau"),
            "https://example.invalid/pkg/foo-1.0.0.luau"
        );
        assert_eq!(
            resolve_package_url(base, "/foo-1.0.0.luau"),
            "https://example.invalid/pkg/foo-1.0.0.luau"
        );
        assert_eq!(
            resolve_package_url(base, "https://cdn.invalid/foo.luau"),
            "https://cdn.invalid/foo.luau"
        );
    }

    #[test]
    fn selects_exact_and_latest_versions() {
        let index = index(
            r#"{"foo": {"versions": {
                "1.9.0": "a",
                "1.10.0": "b",
                "2.0.0": "c"
            }}}"#,
        );
        let package = index.package("foo").unwrap();

        assert_eq!(
            select_version("foo", package, "1.9.0").unwrap(),
            (String::from("1.9.0"), String::from("a"))
        );
        assert_eq!(
            select_version("foo", package, "*").unwrap(),
            (String::from("2.0.0"), String::from("c"))
        );
        assert_eq!(
            select_version("foo", package, "latest").unwrap(),
            (String::from("2.0.0"), String::from("c"))
        );
    }

    #[test]
    fn reports_available_versions_when_one_is_missing() {
        let index = index(r#"{"foo": {"versions": {"1.0.0": "a"}}}"#);
        let package = index.package("foo").unwrap();
        let error = select_version("foo", package, "9.9.9").unwrap_err();
        assert!(error.to_string().contains("1.0.0"), "{error}");
    }

    #[test]
    fn version_keys_order_numerically() {
        assert!(version_sort_key("1.10.0") > version_sort_key("1.9.0"));
        assert!(version_sort_key("2.0.0") > version_sort_key("1.99.99"));
        assert!(version_sort_key("1.0.1") > version_sort_key("1.0.0"));
    }
}
