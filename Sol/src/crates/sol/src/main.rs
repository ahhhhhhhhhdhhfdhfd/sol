#![allow(clippy::cargo_common_metadata)]

use std::{env, io::stderr, process::ExitCode};

#[cfg(feature = "cli")]
pub(crate) mod cli;

pub(crate) mod standalone;

use sol_utils::fmt::Label;

fn main() -> ExitCode {
    // Only install the tracing subscriber when logging was actually asked
    // for. `EnvFilter::from_default_env` keeps an implicit ERROR directive
    // when `RUST_LOG` is unset, but no ERROR events are emitted anywhere in
    // this workspace - so with `RUST_LOG` unset the subscriber could never
    // print anything. Skipping it avoids parsing the filter, building the
    // fmt layer and installing the global dispatcher on every startup.
    if env::var_os("RUST_LOG").is_some_and(|value| !value.is_empty()) {
        tracing_subscriber::fmt()
            .compact()
            .with_env_filter(tracing_subscriber::filter::EnvFilter::from_default_env())
            .with_target(true)
            .with_timer(tracing_subscriber::fmt::time::uptime())
            .with_level(true)
            .with_writer(stderr)
            .init();
    }

    async_io::block_on(async {
        if let Some(bin) = standalone::check() {
            return standalone::run(bin).await.unwrap();
        }

        #[cfg(feature = "cli")]
        {
            match cli::Cli::new().run().await {
                Ok(code) => code,
                Err(err) => {
                    eprintln!("{}\n{err:?}", Label::Error);
                    ExitCode::FAILURE
                }
            }
        }

        #[cfg(not(feature = "cli"))]
        {
            eprintln!("{}\nCLI feature is disabled", Label::Error);
            ExitCode::FAILURE
        }
    })
}
