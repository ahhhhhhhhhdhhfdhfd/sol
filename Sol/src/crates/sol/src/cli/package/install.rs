use std::{
    env,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use async_fs as fs;
use clap::Parser;

use super::{
    MODULES_DIR,
    lockfile::{LOCKFILE_FILE, LockedPackage, Lockfile},
    manifest::{MANIFEST_FILE, Manifest, upsert_dependency},
    registry::{self, DEFAULT_REGISTRY},
    sha256::sha256_hex,
    validate_package_name,
};

/// Install dependencies from sol.toml into sol_modules/
#[derive(Debug, Clone, Parser)]
pub struct InstallCommand {
    /// Package to install, optionally pinned as name@version
    pub package: Option<String>,

    /// Registry index URL, or its base URL
    #[clap(long)]
    pub registry: Option<String>,
}

impl InstallCommand {
    pub async fn run(self) -> Result<ExitCode> {
        let cwd = env::current_dir().context("Failed to determine the current directory")?;
        let manifest_path = cwd.join(MANIFEST_FILE);
        let mut manifest_source = match fs::read_to_string(&manifest_path).await {
            Ok(source) => source,
            Err(error) if error.kind() == ErrorKind::NotFound => bail!(
                "No sol.toml found in {}\nRun `sol init` to create one.",
                cwd.display()
            ),
            Err(error) => {
                return Err(error).context(format!("Failed to read {}", manifest_path.display()));
            }
        };

        let requested = self.package.as_deref().map(parse_package_spec).transpose()?;
        if let Some((name, _)) = &requested {
            validate_package_name(name)?;
        }

        let mut manifest = Manifest::parse(&manifest_source)?;
        if requested.is_none() && manifest.dependencies.is_empty() {
            println!("No dependencies declared in sol.toml, nothing to install.");
            return Ok(ExitCode::SUCCESS);
        }

        let registry = self.registry.unwrap_or_else(|| DEFAULT_REGISTRY.to_string());
        let (_, index) = registry::fetch_index(&registry).await.with_context(|| {
            format!(
                "Failed to fetch the package index from `{registry}`{}",
                if registry == DEFAULT_REGISTRY {
                    " (the default registry is a placeholder - pass --registry with a real index URL)"
                } else {
                    ""
                }
            )
        })?;
        let base = registry::registry_base(&registry);

        // An explicit package is resolved (and pinned in sol.toml when the
        // version is given or the package was not declared) before installing.
        let targets: Vec<(String, String)> = match &requested {
            Some((name, requirement)) => {
                let explicit = requirement.is_some();
                let declared = manifest
                    .dependencies
                    .iter()
                    .find(|(dependency, _)| dependency == name)
                    .map(|(_, declared)| declared.clone());
                let requirement = requirement
                    .clone()
                    .or(declared.clone())
                    .unwrap_or_else(|| String::from("*"));

                let package = index.package(name).with_context(|| {
                    format!("Package '{name}' was not found in the registry index")
                })?;
                let (version, _) = registry::select_version(name, package, &requirement)?;

                // Pin the resolved version when the package is new or the
                // user asked for an explicit version; a declared `*` stays.
                if (declared.is_none() || explicit) && declared.as_deref() != Some(version.as_str())
                {
                    manifest_source = upsert_dependency(&manifest_source, name, &version);
                    fs::write(&manifest_path, &manifest_source).await.with_context(|| {
                        format!("Failed to write {}", manifest_path.display())
                    })?;
                    manifest = Manifest::parse(&manifest_source)?;
                    println!("Updated {name} = \"{version}\" in sol.toml");
                }

                vec![(name.clone(), version)]
            }
            None => manifest.dependencies.clone(),
        };

        let mut lock = read_lockfile(&cwd).await?;

        for (name, requirement) in &targets {
            let package = index
                .package(name)
                .with_context(|| format!("Package '{name}' was not found in the registry index"))?;
            let (version, url) = registry::select_version(name, package, requirement)?;
            let url = registry::resolve_package_url(&base, &url);
            let locked = install_package(&cwd, name, &version, &url).await?;
            let path = module_path(&cwd, name, &version);
            println!(
                "Installed {name} v{version} -> {}",
                display_path(&cwd, &path)
            );
            lock.packages.insert(name.clone(), locked);
        }

        // A full install mirrors sol.toml exactly; installing one package
        // keeps the other locked entries.
        if requested.is_none() {
            lock.packages
                .retain(|name, _| manifest.dependencies.iter().any(|(dep, _)| dep == name));
        }

        let lock_path = cwd.join(LOCKFILE_FILE);
        fs::write(&lock_path, lock.render()?)
            .await
            .with_context(|| format!("Failed to write {}", lock_path.display()))?;
        println!(
            "Wrote {LOCKFILE_FILE} ({} package(s)).",
            lock.packages.len()
        );

        if let Some((name, _)) = &requested
            && let Some(locked) = lock.packages.get(name)
        {
            println!(
                "Use it with require(\"./{MODULES_DIR}/{name}/{}\")",
                locked.version
            );
        }

        Ok(ExitCode::SUCCESS)
    }
}

fn parse_package_spec(spec: &str) -> Result<(String, Option<String>)> {
    let spec = spec.trim();
    if spec.is_empty() {
        bail!("Package name cannot be empty");
    }

    match spec.rsplit_once('@') {
        Some((name, version)) if !name.is_empty() => {
            let version = if version.is_empty() {
                None
            } else {
                Some(version.to_string())
            };
            Ok((name.to_string(), version))
        }
        _ => Ok((spec.to_string(), None)),
    }
}

fn module_path(cwd: &Path, name: &str, version: &str) -> PathBuf {
    cwd.join(MODULES_DIR).join(name).join(format!("{version}.luau"))
}

fn display_path<'a>(cwd: &Path, path: &'a Path) -> std::path::Display<'a> {
    path.strip_prefix(cwd).unwrap_or(path).display()
}

async fn install_package(
    cwd: &Path,
    name: &str,
    version: &str,
    url: &str,
) -> Result<LockedPackage> {
    let bytes = registry::download(url).await?;
    let sha256 = sha256_hex(&bytes);
    let size = bytes.len() as u64;

    let path = module_path(cwd, name, version);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }
    fs::write(&path, &bytes)
        .await
        .with_context(|| format!("Failed to write {}", path.display()))?;

    Ok(LockedPackage {
        version: version.to_string(),
        url: url.to_string(),
        sha256,
        size,
    })
}

async fn read_lockfile(cwd: &Path) -> Result<Lockfile> {
    let path = cwd.join(LOCKFILE_FILE);
    match fs::read_to_string(&path).await {
        Ok(contents) => {
            Lockfile::parse(&contents).with_context(|| format!("Failed to parse {}", path.display()))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Lockfile::default()),
        Err(error) => Err(error).context(format!("Failed to read {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_pinned_package_specs() {
        assert_eq!(
            parse_package_spec("foo").unwrap(),
            (String::from("foo"), None)
        );
        assert_eq!(
            parse_package_spec("foo@1.2.3").unwrap(),
            (String::from("foo"), Some(String::from("1.2.3")))
        );
        assert_eq!(
            parse_package_spec("foo@").unwrap(),
            (String::from("foo"), None)
        );
        assert_eq!(
            parse_package_spec(" foo@1.0.0 ").unwrap(),
            (String::from("foo"), Some(String::from("1.0.0")))
        );
    }

    #[test]
    fn module_path_lives_under_sol_modules() {
        let path = module_path(Path::new("project"), "foo", "1.0.0");
        assert_eq!(
            path,
            Path::new("project").join("sol_modules").join("foo").join("1.0.0.luau")
        );
    }
}
