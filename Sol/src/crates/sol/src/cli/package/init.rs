use std::{
    env,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use async_fs as fs;
use clap::Parser;

use super::manifest::{DEFAULT_ENTRY, DEFAULT_VERSION, MANIFEST_FILE, Manifest};

const GITIGNORE_FILE: &str = ".gitignore";
const MODULES_IGNORE_ENTRY: &str = "sol_modules/";

/// Initialize a new Sol package in a directory
#[derive(Debug, Clone, Parser)]
pub struct InitCommand {
    /// Directory to initialize (defaults to the current directory)
    pub dir: Option<PathBuf>,

    /// Overwrite files that already exist
    #[clap(long)]
    pub force: bool,
}

impl InitCommand {
    pub async fn run(self) -> Result<ExitCode> {
        let cwd = env::current_dir().context("Failed to determine the current directory")?;
        let base = match &self.dir {
            Some(dir) if dir.is_absolute() => dir.clone(),
            Some(dir) => cwd.join(dir),
            None => cwd.clone(),
        };

        let manifest_path = base.join(MANIFEST_FILE);
        if manifest_path.exists() && !self.force {
            bail!(
                "{} already exists (use --force to overwrite)",
                manifest_path.display()
            );
        }

        fs::create_dir_all(base.join("src"))
            .await
            .with_context(|| format!("Failed to create {}", base.display()))?;

        let name = package_name_for(&base);
        let manifest = Manifest {
            name: name.clone(),
            version: DEFAULT_VERSION.to_string(),
            entry: DEFAULT_ENTRY.to_string(),
            dependencies: Vec::new(),
        };

        let mut created = Vec::new();
        let mut kept = Vec::new();

        write_scaffold_file(
            &manifest_path,
            &manifest.render(),
            self.force,
            &mut created,
            &mut kept,
        )
        .await?;
        write_scaffold_file(
            &base.join(DEFAULT_ENTRY),
            &format!("print(\"Hello from {name}!\")\n"),
            self.force,
            &mut created,
            &mut kept,
        )
        .await?;

        // .gitignore is merged, never overwritten: appending one entry is
        // safe even without --force.
        let gitignore = update_gitignore(&base.join(GITIGNORE_FILE)).await?;

        println!(
            "Initialized package '{name}' v{DEFAULT_VERSION} in {}",
            base.display()
        );
        for path in &created {
            println!("  created {}", display_path(&cwd, path));
        }
        for path in &kept {
            println!(
                "  kept    {} (use --force to overwrite)",
                display_path(&cwd, path)
            );
        }
        match gitignore {
            GitignoreAction::Created => {
                println!("  created {GITIGNORE_FILE} (with {MODULES_IGNORE_ENTRY})");
            }
            GitignoreAction::Updated => {
                println!("  updated {GITIGNORE_FILE} (added {MODULES_IGNORE_ENTRY})");
            }
            GitignoreAction::Unchanged => {
                println!("  kept    {GITIGNORE_FILE} (already ignores {MODULES_IGNORE_ENTRY})");
            }
        }
        println!("Next: sol run {DEFAULT_ENTRY}");

        Ok(ExitCode::SUCCESS)
    }
}

async fn write_scaffold_file(
    path: &Path,
    contents: &str,
    force: bool,
    created: &mut Vec<PathBuf>,
    kept: &mut Vec<PathBuf>,
) -> Result<()> {
    if path.exists() && !force {
        kept.push(path.to_path_buf());
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }
    fs::write(path, contents)
        .await
        .with_context(|| format!("Failed to write {}", path.display()))?;
    created.push(path.to_path_buf());
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitignoreAction {
    Created,
    Updated,
    Unchanged,
}

async fn update_gitignore(path: &Path) -> Result<GitignoreAction> {
    let existing = match fs::read_to_string(path).await {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error).context(format!("Failed to read {}", path.display())),
    };

    let Some(mut contents) = existing else {
        fs::write(path, format!("{MODULES_IGNORE_ENTRY}\n"))
            .await
            .with_context(|| format!("Failed to write {}", path.display()))?;
        return Ok(GitignoreAction::Created);
    };

    if contents
        .lines()
        .any(|line| line.trim().trim_end_matches('/') == MODULES_IGNORE_ENTRY.trim_end_matches('/'))
    {
        return Ok(GitignoreAction::Unchanged);
    }

    let newline = if contents.contains("\r\n") { "\r\n" } else { "\n" };
    if !contents.is_empty() && !contents.ends_with('\n') {
        contents.push_str(newline);
    }
    contents.push_str(MODULES_IGNORE_ENTRY);
    contents.push_str(newline);
    fs::write(path, contents)
        .await
        .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(GitignoreAction::Updated)
}

/// Derives a package name from the target directory name.
fn package_name_for(directory: &Path) -> String {
    let raw = directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sanitized = sanitize_package_name(&raw);
    if sanitized.is_empty() {
        String::from("sol-project")
    } else {
        sanitized
    }
}

/// Lowercases and maps anything outside `[a-z0-9_-]` to a single `-`.
fn sanitize_package_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_dash = false;
    for character in raw.chars() {
        let character = character.to_ascii_lowercase();
        if character.is_ascii_alphanumeric() || character == '_' {
            out.push(character);
            pending_dash = false;
        } else if !pending_dash {
            out.push('-');
            pending_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

fn display_path<'a>(cwd: &Path, path: &'a Path) -> std::path::Display<'a> {
    path.strip_prefix(cwd).unwrap_or(path).display()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_directory_names_into_package_names() {
        assert_eq!(sanitize_package_name("hello_pkg"), "hello_pkg");
        assert_eq!(sanitize_package_name("Default Project"), "default-project");
        assert_eq!(sanitize_package_name("My  Cool!!Pkg"), "my-cool-pkg");
        assert_eq!(sanitize_package_name("--edge--"), "edge");
        assert_eq!(sanitize_package_name("!!!"), "");
    }

    #[test]
    fn package_name_falls_back_when_directory_has_none() {
        assert_eq!(package_name_for(Path::new("")), "sol-project");
        assert_eq!(package_name_for(Path::new("work/My Game")), "my-game");
    }
}
