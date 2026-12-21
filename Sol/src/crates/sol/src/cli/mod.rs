use std::{env::args_os, ffi::OsString, process::ExitCode};

use anyhow::Result;
use clap::{Parser, Subcommand};

pub(crate) mod build;
pub(crate) mod list;
pub(crate) mod package;
pub(crate) mod repl;
pub(crate) mod run;
pub(crate) mod setup;
pub(crate) mod utils;

pub use self::{
    build::BuildCommand,
    list::ListCommand,
    package::{InitCommand, InstallCommand, ListPackagesCommand, RemoveCommand},
    repl::ReplCommand,
    run::RunCommand,
    setup::SetupCommand,
};

#[derive(Debug, Clone, Subcommand)]
pub enum CliSubcommand {
    Run(RunCommand),
    List(ListCommand),
    Setup(SetupCommand),
    Build(BuildCommand),
    Repl(ReplCommand),
    Init(InitCommand),
    Install(InstallCommand),
    Remove(RemoveCommand),
    ListPackages(ListPackagesCommand),
}

impl Default for CliSubcommand {
    fn default() -> Self {
        Self::Repl(ReplCommand::default())
    }
}

/// Sol, a standalone Luau runtime
#[derive(Parser, Debug, Default, Clone)]
#[command(name = "sol", version, about, long_about = None)]
pub struct Cli {
    #[clap(subcommand)]
    subcommand: Option<CliSubcommand>,
}

impl Cli {
    pub fn new() -> Self {
        // Collect argv once: the previous code called args_os() up to four
        // times (nth(1), nth(2), skip(3), and again inside clap's parse),
        // re-reading the process argument block each time.
        let mut argv: Vec<OsString> = args_os().collect();
        // TODO: Figure out if there is a better way to do this using clap ... ?
        // https://github.com/sol-org/sol/issues/253
        if argv
            .get(1)
            .is_some_and(|arg| arg.eq_ignore_ascii_case("run"))
        {
            // Non-UTF-8 script paths fall through to clap, which reports them.
            if argv.get(2).and_then(|arg| arg.to_str()).is_none() {
                return Self::parse(); // Will fail and return the help message
            }

            // Move the strings out of argv instead of cloning them: on this
            // path argv is not used again. Non-UTF-8 arguments are dropped,
            // exactly like the previous `to_str().map(String::from)`.
            let mut rest = argv.split_off(2).into_iter();
            let script_path = rest
                .next()
                .and_then(|arg| arg.into_string().ok())
                .expect("script path was checked to be valid UTF-8 above");
            let script_args = rest
                .filter_map(|arg| arg.into_string().ok())
                .collect::<Vec<_>>();

            Self {
                subcommand: Some(CliSubcommand::Run(RunCommand {
                    script_path,
                    script_args,
                })),
            }
        } else {
            // Hand clap the argv already collected instead of letting
            // `Self::parse()` read the process argument block a second time.
            Self::parse_from(argv)
        }
    }

    pub async fn run(self) -> Result<ExitCode> {
        match self.subcommand.unwrap_or_default() {
            CliSubcommand::Run(cmd) => cmd.run().await,
            CliSubcommand::List(cmd) => cmd.run().await,
            CliSubcommand::Setup(cmd) => cmd.run().await,
            CliSubcommand::Build(cmd) => cmd.run().await,
            CliSubcommand::Repl(cmd) => cmd.run().await,
            CliSubcommand::Init(cmd) => cmd.run().await,
            CliSubcommand::Install(cmd) => cmd.run().await,
            CliSubcommand::Remove(cmd) => cmd.run().await,
            CliSubcommand::ListPackages(cmd) => cmd.run().await,
        }
    }
}
