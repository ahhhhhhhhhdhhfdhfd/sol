use std::{env, io::ErrorKind, process::ExitCode};

use anyhow::{Context, Result};
use async_fs as fs;
use clap::Parser;

use super::lockfile::{LOCKFILE_FILE, Lockfile};

/// List packages pinned in sol.lock
#[derive(Debug, Clone, Parser)]
pub struct ListPackagesCommand {
    /// Print the lockfile as JSON
    #[clap(long)]
    pub json: bool,
}

impl ListPackagesCommand {
    pub async fn run(self) -> Result<ExitCode> {
        let cwd = env::current_dir().context("Failed to determine the current directory")?;
        let path = cwd.join(LOCKFILE_FILE);

        let lock = match fs::read_to_string(&path).await {
            Ok(contents) => Lockfile::parse(&contents)
                .with_context(|| format!("Failed to parse {}", path.display()))?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if !self.json {
                    println!("No packages installed ({LOCKFILE_FILE} not found).");
                    return Ok(ExitCode::SUCCESS);
                }
                Lockfile::default()
            }
            Err(error) => {
                return Err(error).context(format!("Failed to read {}", path.display()));
            }
        };

        if self.json {
            print!("{}", lock.render()?);
            return Ok(ExitCode::SUCCESS);
        }

        if lock.packages.is_empty() {
            println!("No packages installed.");
            return Ok(ExitCode::SUCCESS);
        }

        println!("Packages in {LOCKFILE_FILE}:");
        let name_width = lock
            .packages
            .keys()
            .map(String::len)
            .max()
            .unwrap_or_default();
        for (name, package) in &lock.packages {
            let padding = " ".repeat(name_width.saturating_sub(name.len()));
            let short_sha: String = package.sha256.chars().take(12).collect();
            println!(
                "  {name}{padding}  {:<12} {:>10} B  sha256 {short_sha}",
                package.version, package.size
            );
        }

        Ok(ExitCode::SUCCESS)
    }
}
