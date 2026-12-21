use std::{env, io::ErrorKind, process::ExitCode};

use anyhow::{Context, Result, bail};
use async_fs as fs;
use clap::Parser;

use super::{
    MODULES_DIR,
    lockfile::{LOCKFILE_FILE, Lockfile},
    manifest::{MANIFEST_FILE, remove_dependency},
    validate_package_name,
};

/// Remove a package from sol.toml, sol.lock and sol_modules/
#[derive(Debug, Clone, Parser)]
pub struct RemoveCommand {
    /// Package name to remove
    pub name: String,
}

impl RemoveCommand {
    pub async fn run(self) -> Result<ExitCode> {
        validate_package_name(&self.name)?;

        let cwd = env::current_dir().context("Failed to determine the current directory")?;
        let manifest_path = cwd.join(MANIFEST_FILE);
        let source = match fs::read_to_string(&manifest_path).await {
            Ok(source) => source,
            Err(error) if error.kind() == ErrorKind::NotFound => bail!(
                "No sol.toml found in {}\nRun `sol init` to create one.",
                cwd.display()
            ),
            Err(error) => {
                return Err(error).context(format!("Failed to read {}", manifest_path.display()));
            }
        };

        let Some(updated) = remove_dependency(&source, &self.name) else {
            bail!(
                "Package '{}' is not listed under [dependencies] in sol.toml",
                self.name
            );
        };
        fs::write(&manifest_path, updated)
            .await
            .with_context(|| format!("Failed to write {}", manifest_path.display()))?;
        println!("Removed {} from sol.toml", self.name);

        let lock_path = cwd.join(LOCKFILE_FILE);
        if lock_path.exists() {
            let contents = fs::read_to_string(&lock_path)
                .await
                .with_context(|| format!("Failed to read {}", lock_path.display()))?;
            let mut lock = Lockfile::parse(&contents)
                .with_context(|| format!("Failed to parse {}", lock_path.display()))?;
            if lock.packages.remove(&self.name).is_some() {
                fs::write(&lock_path, lock.render()?)
                    .await
                    .with_context(|| format!("Failed to write {}", lock_path.display()))?;
                println!("Removed {} from {LOCKFILE_FILE}", self.name);
            }
        }

        let module_dir = cwd.join(MODULES_DIR).join(&self.name);
        if module_dir.exists() {
            fs::remove_dir_all(&module_dir)
                .await
                .with_context(|| format!("Failed to remove {}", module_dir.display()))?;
            println!("Removed {}", module_dir.display());
        }

        Ok(ExitCode::SUCCESS)
    }
}
