use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use async_fs as fs;
use clap::Parser;
use console::style;
use sol_utils::path::{append_extension, clean_path_and_make_absolute};

use crate::standalone::metadata::Metadata;

mod base_exe;
mod bundle;
mod files;
mod result;
mod target;

use self::base_exe::get_or_download_base_executable;
use self::bundle::{plan_bundle, render_bundle};
use self::files::{remove_source_file_ext, write_executable_file_to};
use self::target::{BuildTarget, BuildTargetOS};

/// Build a standalone executable, or bundle scripts into one file
#[derive(Debug, Clone, Parser)]
pub struct BuildCommand {
    /// The path to the input file(s) - multiple files require --bundle
    #[clap(required = true, value_name = "INPUT")]
    pub input: Vec<PathBuf>,

    /// The path to the output file - defaults to the
    /// input file path with an executable extension
    /// (or `.bundle.luau` when bundling)
    #[clap(short, long)]
    pub output: Option<PathBuf>,

    /// The target to compile for in the format `os-arch` -
    /// defaults to the os and arch of the current system
    #[clap(short, long)]
    pub target: Option<BuildTarget>,

    /// Concatenate all listed .luau files into one output script, in order -
    /// each file is guarded as a module, and relative requires between the
    /// listed files are rewritten to resolve inside the bundle
    #[clap(long)]
    pub bundle: bool,
}

impl BuildCommand {
    pub async fn run(self) -> Result<ExitCode> {
        if self.bundle && self.target.is_some() {
            bail!("--target only applies to standalone executable builds, not --bundle");
        }

        // Derive target spec to use, or default to the current host system
        let target = self
            .target
            .clone()
            .unwrap_or_else(BuildTarget::current_system);

        // Derive paths to use, and make sure the output path is
        // not the same as any input, so that we don't overwrite it
        let mut output_path = self.output.clone().unwrap_or_else(|| {
            let first = &self.input[0];
            if self.bundle {
                append_extension(remove_source_file_ext(first), "bundle.luau")
            } else {
                remove_source_file_ext(first)
            }
        });
        if !self.bundle && target.os == BuildTargetOS::Windows {
            let has_exe_ext = output_path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
            if !has_exe_ext {
                let mut os_string = output_path.into_os_string();
                os_string.push(".exe");
                output_path = PathBuf::from(os_string);
            }
        }
        let output_key = clean_path_and_make_absolute(&output_path);
        if self
            .input
            .iter()
            .any(|input| clean_path_and_make_absolute(input) == output_key)
        {
            if self.output.is_some() {
                bail!("output path cannot be the same as input path");
            }
            bail!(
                "output path cannot be the same as input path, please specify a different output path"
            );
        }

        if self.bundle {
            return run_bundle(&self.input, &output_path).await;
        }
        let input = &self.input[0];
        if self.input.len() > 1 {
            bail!(
                "got {} input files, but building a standalone executable takes exactly one - \
                 pass --bundle to combine multiple files into one script",
                self.input.len()
            );
        }

        // Try to read the given input file
        // FUTURE: We should try and resolve a full require file graph using the input
        // path here instead, see the notes in the `standalone` module for more details
        let source_code = fs::read(input).await.context("failed to read input file")?;

        // Derive the base executable path based on the arguments provided
        let base_exe_path = get_or_download_base_executable(target).await?;

        // Read the contents of the sol interpreter as our starting point
        println!(
            "Compiling standalone binary from {}",
            style(input.display()).green()
        );
        let patched_bin = Metadata::create_env_patched_bin(base_exe_path, source_code)
            .await
            .with_context(|| format!("failed to build {}", input.display()))?;

        // And finally write the patched binary to the output file
        println!(
            "Writing standalone binary to {}",
            style(output_path.display()).blue()
        );
        write_executable_file_to(output_path, patched_bin).await?; // Read & execute for all, write for owner

        Ok(ExitCode::SUCCESS)
    }
}

async fn run_bundle(inputs: &[PathBuf], output_path: &Path) -> Result<ExitCode> {
    let plan = plan_bundle(inputs).await?;
    let rendered = render_bundle(&plan);
    let compiler = mlua::prelude::LuaCompiler::new().set_optimization_level(2);
    if let Err(error) = compiler.compile(&rendered) {
        // Only retry individual modules on failure, for file-relative diagnostics.
        for module in &plan.modules {
            compiler
                .compile(&module.source)
                .with_context(|| format!("failed to compile {}", module.path.display()))?;
        }
        return Err(error).context("failed to compile the generated bundle");
    }

    println!(
        "Bundled {} module(s) into one script (entry: {})",
        plan.modules.len(),
        style(&plan.entry).green()
    );
    for module in &plan.modules {
        println!("  {} {}", style("-").dim(), module.path.display());
    }
    println!(
        "Writing bundled script to {}",
        style(output_path.display()).blue()
    );
    fs::write(output_path, rendered)
        .await
        .context("failed to write bundled output")?;

    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::build::target::{BuildTargetArch, BuildTargetOS};
    use std::path::Path;

    #[test]
    fn test_output_path_handling() {
        let windows_target = BuildTarget {
            os: BuildTargetOS::Windows,
            arch: BuildTargetArch::X86_64,
        };
        let unix_target = BuildTarget {
            os: BuildTargetOS::Linux,
            arch: BuildTargetArch::X86_64,
        };

        // Case 1: Windows target, no .exe extension
        let p = PathBuf::from("SomeTool-v1.2.3-windows-x86_64");
        let mut output_path = p;
        if windows_target.os == BuildTargetOS::Windows {
            let has_exe_ext = output_path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
            if !has_exe_ext {
                let mut os_string = output_path.into_os_string();
                os_string.push(".exe");
                output_path = PathBuf::from(os_string);
            }
        }
        assert_eq!(output_path, Path::new("SomeTool-v1.2.3-windows-x86_64.exe"));

        // Case 2: Windows target, already has .exe extension
        let p = PathBuf::from("SomeTool-v1.2.3-windows-x86_64.exe");
        let mut output_path = p;
        if windows_target.os == BuildTargetOS::Windows {
            let has_exe_ext = output_path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
            if !has_exe_ext {
                let mut os_string = output_path.into_os_string();
                os_string.push(".exe");
                output_path = PathBuf::from(os_string);
            }
        }
        assert_eq!(output_path, Path::new("SomeTool-v1.2.3-windows-x86_64.exe"));

        // Case 3: Unix target, has dot in filename
        let p = PathBuf::from("SomeTool-v1.2.3-linux-x86_64");
        let mut output_path = p;
        if unix_target.os == BuildTargetOS::Windows {
            let has_exe_ext = output_path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
            if !has_exe_ext {
                let mut os_string = output_path.into_os_string();
                os_string.push(".exe");
                output_path = PathBuf::from(os_string);
            }
        }
        assert_eq!(output_path, Path::new("SomeTool-v1.2.3-linux-x86_64"));
    }

    #[test]
    fn test_bundle_output_defaults_to_bundle_luau() {
        let input = PathBuf::from("scripts/main.luau");
        let output = append_extension(remove_source_file_ext(&input), "bundle.luau");
        assert_eq!(output, Path::new("scripts/main.bundle.luau"));

        let input = PathBuf::from("scripts/main");
        let output = append_extension(remove_source_file_ext(&input), "bundle.luau");
        assert_eq!(output, Path::new("scripts/main.bundle.luau"));
    }
}
