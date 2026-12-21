use std::{io::ErrorKind, path::PathBuf, process::ExitCode};

use anyhow::{Context, Result};
use async_fs as fs;
use clap::Parser;
use directories::UserDirs;
use serde_json::Value as JsonValue;
use thiserror::Error;

const LUAURC_PATH: &str = ".luaurc";
const LUNE_ALIAS: &str = "sol";

/// Set up type definitions for your editor
#[derive(Debug, Clone, Parser)]
pub struct SetupCommand {
    /// Rewrite files even when they are already up to date
    #[clap(long)]
    pub force: bool,
}

impl SetupCommand {
    pub async fn run(self) -> Result<ExitCode> {
        let typedefs = generate_typedef_files_from_definitions(self.force)
            .await
            .context("Failed to generate typedef files")?;

        let mut luaurc = read_luaurc().await?;
        let alias_changed = merge_luaurc_alias(&mut luaurc, sol_version());
        let luaurc_written = if alias_changed || self.force {
            write_luaurc(&luaurc).await?;
            true
        } else {
            false
        };

        println!("Type definitions for Sol v{} are set up.", sol_version());
        println!(
            "  typedefs: {} written, {} already up to date",
            typedefs.written, typedefs.unchanged
        );
        println!("  directory: {}", typedefs.dir.display());
        println!(
            "  .luaurc:  {}",
            if luaurc_written {
                "written"
            } else {
                "already up to date"
            }
        );
        println!("You may need to restart your editor for the changes to take effect.");

        Ok(ExitCode::SUCCESS)
    }
}

#[derive(Debug, Clone, Copy, Error)]
enum SetupError {
    #[error("Failed to read settings")]
    Read,
    #[error("Failed to write settings")]
    Write,
    #[error("Failed to parse settings")]
    Deserialize,
    #[error("Failed to create settings")]
    Serialize,
}

fn sol_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(Debug, Clone, Default)]
struct TypedefStats {
    written: usize,
    unchanged: usize,
    dir: PathBuf,
}

async fn read_luaurc() -> Result<JsonValue, SetupError> {
    match fs::read(LUAURC_PATH).await {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(JsonValue::Object(serde_json::Map::new())),
        Err(_) => Err(SetupError::Read),
        Ok(contents) => serde_json::from_slice(&contents).map_err(|_| SetupError::Deserialize),
    }
}

async fn write_luaurc(luaurc: &JsonValue) -> Result<(), SetupError> {
    let mut json = serde_json::to_vec_pretty(luaurc).map_err(|_| SetupError::Serialize)?;
    json.push(b'\n');
    fs::write(LUAURC_PATH, json)
        .await
        .map_err(|_| SetupError::Write)
}

/// Adds (or refreshes) the `sol` alias in a `.luaurc` value.
///
/// Returns whether anything changed, so callers can skip rewriting the file.
fn merge_luaurc_alias(luaurc: &mut JsonValue, version: &str) -> bool {
    let JsonValue::Object(root) = luaurc else {
        return false;
    };
    let target = JsonValue::String(format!("~/.sol/.typedefs/{version}/"));

    match root.get_mut("aliases") {
        Some(JsonValue::Object(aliases)) => {
            if aliases.get(LUNE_ALIAS) == Some(&target) {
                false
            } else {
                aliases.insert(String::from(LUNE_ALIAS), target);
                true
            }
        }
        Some(slot) => {
            let mut aliases = serde_json::Map::new();
            aliases.insert(String::from(LUNE_ALIAS), target);
            *slot = JsonValue::Object(aliases);
            true
        }
        None => {
            let mut aliases = serde_json::Map::new();
            aliases.insert(String::from(LUNE_ALIAS), target);
            root.insert(String::from("aliases"), JsonValue::Object(aliases));
            true
        }
    }
}

fn should_write_typedef(existing: Option<&[u8]>, new: &[u8], force: bool) -> bool {
    force || existing != Some(new)
}

async fn generate_typedef_files_from_definitions(force: bool) -> Result<TypedefStats> {
    let cache_dir = UserDirs::new()
        .context("Failed to find user home directory")?
        .home_dir()
        .join(".sol")
        .join(".typedefs")
        .join(sol_version());

    fs::create_dir_all(&cache_dir).await?;

    let mut stats = TypedefStats {
        dir: cache_dir.clone(),
        ..Default::default()
    };

    for builtin in sol_std::SolStandardLibrary::ALL {
        let name = builtin.name().to_lowercase();
        let path = cache_dir.join(&name).with_extension("luau");
        let contents = builtin.typedefs();

        let existing = fs::read(&path).await.ok();
        if should_write_typedef(existing.as_deref(), contents.as_bytes(), force) {
            fs::write(&path, contents).await?;
            stats.written += 1;
        } else {
            stats.unchanged += 1;
        }
    }

    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merges_alias_into_empty_luaurc() {
        let mut luaurc = json!({});
        assert!(merge_luaurc_alias(&mut luaurc, "0.11.2"));
        assert_eq!(
            luaurc["aliases"]["sol"],
            json!("~/.sol/.typedefs/0.11.2/")
        );
    }

    #[test]
    fn leaves_up_to_date_alias_alone() {
        let mut luaurc = json!({ "aliases": { "sol": "~/.sol/.typedefs/0.11.2/" } });
        let before = luaurc.clone();
        assert!(!merge_luaurc_alias(&mut luaurc, "0.11.2"));
        assert_eq!(luaurc, before);
    }

    #[test]
    fn refreshes_stale_alias_and_keeps_other_aliases() {
        let mut luaurc = json!({
            "aliases": { "sol": "~/.sol/.typedefs/0.10.0/", "custom": "./lib/" }
        });
        assert!(merge_luaurc_alias(&mut luaurc, "0.11.2"));
        assert_eq!(
            luaurc["aliases"]["sol"],
            json!("~/.sol/.typedefs/0.11.2/")
        );
        assert_eq!(luaurc["aliases"]["custom"], json!("./lib/"));
    }

    #[test]
    fn replaces_non_object_aliases() {
        let mut luaurc = json!({ "aliases": "not-an-object" });
        assert!(merge_luaurc_alias(&mut luaurc, "0.11.2"));
        assert_eq!(
            luaurc["aliases"]["sol"],
            json!("~/.sol/.typedefs/0.11.2/")
        );
    }

    #[test]
    fn ignores_non_object_luaurc() {
        let mut luaurc = json!(["not", "an", "object"]);
        let before = luaurc.clone();
        assert!(!merge_luaurc_alias(&mut luaurc, "0.11.2"));
        assert_eq!(luaurc, before);
    }

    #[test]
    fn typedef_write_decision() {
        assert!(should_write_typedef(None, b"new", false));
        assert!(!should_write_typedef(Some(b"new"), b"new", false));
        assert!(should_write_typedef(Some(b"old"), b"new", false));
        assert!(should_write_typedef(Some(b"new"), b"new", true));
    }
}
