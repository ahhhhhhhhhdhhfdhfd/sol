use std::{path::Path, process::ExitCode};

use anyhow::{Context, Result};
use async_fs as fs;
use clap::Parser;
use directories::UserDirs;
use rustyline::{Config, Editor, error::ReadlineError, history::MemHistory};

use sol::Runtime;

use crate::cli::utils::luau::is_incomplete_input;

const MESSAGE_WELCOME: &str = concat!("Sol v", env!("CARGO_PKG_VERSION"));
const MESSAGE_INTERRUPT: &str = "Interrupt: ^C again to exit";
const MESSAGE_INTERRUPT_CLEARED: &str = "Interrupt: input cleared";
const HISTORY_FILE_NAME: &str = ".sol_history";
const HISTORY_FILE_VERSION: &str = "#V2";

const MESSAGE_HELP: &str = "\
REPL commands:
  :help, :h            show this help
  :quit, :q, :exit     leave the REPL
  :history             print this session's history
  :reset               discard the current multi-line input

Anything else is Luau. Input that opens a block (if/for/while/function/do/repeat)
continues on the next line until the block is closed.";

enum PromptState {
    Regular,
    Continuation,
}

/// Launch an interactive REPL (default)
#[derive(Debug, Clone, Default, Parser)]
pub struct ReplCommand {}

impl ReplCommand {
    pub async fn run(self) -> Result<ExitCode> {
        println!("{MESSAGE_WELCOME}");

        let history_file_path = UserDirs::new()
            .context("Failed to find user home directory")?
            .home_dir()
            .join(HISTORY_FILE_NAME);

        // History stays in memory for the whole session, and is only
        // written back to disk when the REPL exits.
        let mut history_entries = read_history(&history_file_path).await;

        let mut repl =
            Editor::<(), MemHistory>::with_history(Config::default(), MemHistory::new())?;
        for entry in &history_entries {
            repl.add_history_entry(entry.as_str())?;
        }

        let mut interrupt_counter = 0;
        let mut prompt_state = PromptState::Regular;
        let mut source_code = String::new();

        let mut sol_instance = Runtime::new()?;

        let exit_status = loop {
            let prompt = match prompt_state {
                PromptState::Regular => "> ",
                PromptState::Continuation => ">> ",
            };

            let line = match repl.readline(prompt) {
                Ok(line) => line,
                Err(ReadlineError::Eof) => break ExitCode::SUCCESS,
                Err(ReadlineError::Interrupted) => {
                    if !source_code.is_empty() {
                        source_code.clear();
                        prompt_state = PromptState::Regular;
                        interrupt_counter = 0;
                        println!("{MESSAGE_INTERRUPT_CLEARED}");
                        continue;
                    }
                    interrupt_counter += 1;
                    if interrupt_counter == 1 {
                        println!("{MESSAGE_INTERRUPT}");
                        continue;
                    }
                    break ExitCode::SUCCESS;
                }
                Err(err) => {
                    eprintln!("REPL ERROR: {err}");
                    break ExitCode::FAILURE;
                }
            };

            interrupt_counter = 0;

            // `::label::` is Luau, every other leading ':' is a REPL command
            if line.starts_with(':') && !line.starts_with("::") {
                match line.as_str() {
                    ":help" | ":h" | ":?" => println!("{MESSAGE_HELP}"),
                    ":quit" | ":q" | ":exit" => break ExitCode::SUCCESS,
                    ":history" => {
                        for (index, entry) in history_entries.iter().enumerate() {
                            println!("{index:>4}  {entry}");
                        }
                    }
                    ":reset" => {
                        source_code.clear();
                        prompt_state = PromptState::Regular;
                    }
                    other => eprintln!("unknown REPL command '{other}' - try :help"),
                }
                continue;
            }

            match prompt_state {
                PromptState::Regular => source_code = line,
                PromptState::Continuation => append_line(&mut source_code, &line),
            }

            // While a block is still open, keep reading instead of handing
            // partial input to the runtime.
            if is_incomplete_input(&source_code) {
                prompt_state = PromptState::Continuation;
                continue;
            }

            let code = std::mem::take(&mut source_code);
            prompt_state = PromptState::Regular;

            if code.trim().is_empty() {
                continue;
            }

            match sol_instance.run_custom("REPL", &code).await {
                Ok(_) => record_history(&mut repl, &mut history_entries, &code)?,
                Err(err) if err.is_incomplete_input() => {
                    // The runtime is a better judge than the heuristic -
                    // keep the chunk and continue on the next line.
                    source_code = code;
                    prompt_state = PromptState::Continuation;
                }
                Err(err) => {
                    eprintln!("{err}");
                    record_history(&mut repl, &mut history_entries, &code)?;
                }
            }
        };

        write_history(&history_file_path, &history_entries).await;

        Ok(exit_status)
    }
}

fn append_line(buffer: &mut String, line: &str) {
    if !buffer.is_empty() && !buffer.ends_with('\n') {
        buffer.push('\n');
    }
    buffer.push_str(line);
}

fn record_history(
    repl: &mut Editor<(), MemHistory>,
    entries: &mut Vec<String>,
    code: &str,
) -> Result<()> {
    repl.add_history_entry(code)?;
    entries.push(code.to_string());
    Ok(())
}

async fn read_history(path: &Path) -> Vec<String> {
    match fs::read_to_string(path).await {
        Ok(contents) => parse_history(&contents),
        Err(_) => Vec::new(),
    }
}

async fn write_history(path: &Path, entries: &[String]) {
    if let Err(err) = fs::write(path, render_history(entries)).await {
        eprintln!("failed to save REPL history: {err}");
    }
}

fn parse_history(contents: &str) -> Vec<String> {
    let v2 = contents.starts_with(HISTORY_FILE_VERSION);
    let mut lines = contents.lines();
    if v2 {
        lines.next();
    }
    lines
        .filter(|line| !line.is_empty())
        .map(|line| {
            if v2 {
                unescape_history_entry(line)
            } else {
                line.to_string()
            }
        })
        .collect()
}

fn render_history(entries: &[String]) -> String {
    let mut out = String::from(HISTORY_FILE_VERSION);
    out.push('\n');
    for entry in entries {
        out.push_str(&escape_history_entry(entry));
        out.push('\n');
    }
    out
}

fn escape_history_entry(entry: &str) -> String {
    let mut out = String::with_capacity(entry.len());
    for c in entry.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_history_entry(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_round_trips_multiline_entries() {
        let entries = vec![
            "print(1)".to_string(),
            "if true then\n\tprint(\"two\")\nend".to_string(),
            "local path = \"C:\\\\tmp\\\\x\"".to_string(),
        ];
        let rendered = render_history(&entries);
        assert!(rendered.starts_with("#V2\n"));
        assert_eq!(parse_history(&rendered), entries);
    }

    #[test]
    fn history_reads_legacy_line_format() {
        let legacy = "print(1)\nprint(2)\n";
        assert_eq!(
            parse_history(legacy),
            vec!["print(1)".to_string(), "print(2)".to_string()]
        );
    }

    #[test]
    fn history_skips_empty_lines() {
        assert_eq!(
            parse_history("#V2\n\nprint(1)\n\n"),
            vec!["print(1)".to_string()]
        );
    }

    #[test]
    fn append_line_keeps_lines_separate() {
        let mut buffer = String::new();
        append_line(&mut buffer, "if true then");
        append_line(&mut buffer, "print(1)");
        append_line(&mut buffer, "end");
        assert_eq!(buffer, "if true then\nprint(1)\nend");

        let mut buffer = String::from("print(1)\n");
        append_line(&mut buffer, "print(2)");
        assert_eq!(buffer, "print(1)\nprint(2)");
    }
}
