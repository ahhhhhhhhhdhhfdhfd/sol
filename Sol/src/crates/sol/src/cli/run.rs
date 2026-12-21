use std::{env, io::stdin, process::ExitCode};

use anyhow::{Context, Result};
use blocking::Unblock;
use clap::Parser;
use futures_lite::prelude::*;

use sol::Runtime;

use super::utils::files::discover_script_path_including_sol_dirs;

/// Run a script
#[derive(Debug, Clone, Parser)]
pub struct RunCommand {
    /// Script name or full path to the file to run
    pub(super) script_path: String,
    /// Arguments to pass to the script, stored in process.args
    pub(super) script_args: Vec<String>,
}

impl RunCommand {
    pub async fn run(self) -> Result<ExitCode> {
        // Check if the user has explicitly disabled JIT (on by default)
        let jit_disabled = env::var("SOL_LUAU_JIT").is_ok_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        });

        // Figure out if we should run stdin or run a file,
        // reading from stdin is marked by passing a single "-"
        // (dash) as the script name to run to the cli.
        //
        // The path is resolved before the runtime is created: an invalid
        // path should fail right away, not after paying for a whole VM.
        let file_path = if &self.script_path == "-" {
            None
        } else {
            Some(discover_script_path_including_sol_dirs(&self.script_path)?)
        };

        // Create a new sol runtime with all globals & run the script
        let mut rt = Runtime::new()?
            .with_args(self.script_args)
            .with_jit(!jit_disabled);

        let result = if let Some(file_path) = file_path {
            rt.run_file(file_path).await
        } else {
            let mut stdin_contents = Vec::new();
            Unblock::new(stdin())
                .read_to_end(&mut stdin_contents)
                .await
                .context("Failed to read script contents from stdin")?;
            rt.run_custom("stdin", stdin_contents).await
        };

        Ok(match result {
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
            Ok(values) => ExitCode::from(values.status()),
        })
    }
}
