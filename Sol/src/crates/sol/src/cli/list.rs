use std::{fmt::Write as _, process::ExitCode};

use anyhow::Result;
use clap::Parser;
use serde::Serialize;

use super::utils::listing::{find_sol_scripts, sort_sol_scripts, write_sol_scripts_list};

/// List scripts available to run, plus the standard libraries and globals
#[derive(Debug, Clone, Parser)]
pub struct ListCommand {
    /// Print the listing as JSON instead of human-readable text
    #[clap(long)]
    pub json: bool,
}

/// One discoverable script, from the current directory or the home directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScriptEntry {
    pub name: String,
    pub description: String,
}

/// Everything `sol list` reports, in both output modes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListOutput {
    /// Scripts found in `./sol` or `./.sol` for the current directory.
    pub scripts: Vec<ScriptEntry>,
    /// Scripts found in `~/sol` or `~/.sol`.
    pub global_scripts: Vec<ScriptEntry>,
    /// Standard libraries available through `require("@sol/...")`.
    pub libraries: Vec<String>,
    /// Standard globals injected into the runtime.
    pub globals: Vec<String>,
}

impl ListCommand {
    pub async fn run(self) -> Result<ExitCode> {
        let sorted_relative = find_sol_scripts(false).await.map(sort_sol_scripts);

        let sorted_home_dir = find_sol_scripts(true).await.map(sort_sol_scripts);
        if sorted_home_dir.is_err()
            && let Err(e) = sorted_relative
        {
            eprintln!("{e}");
            return Ok(ExitCode::FAILURE);
        }

        let output = collect_list_output(
            sorted_relative.unwrap_or_default(),
            sorted_home_dir.unwrap_or_default(),
        );

        if self.json {
            println!("{}", serde_json::to_string_pretty(&output)?);
        } else {
            print!("{}", render_list_output(&output)?);
        }

        Ok(ExitCode::SUCCESS)
    }
}

/// Assembles the listing from discovered scripts and the compiled-in
/// standard library / global registries.
pub fn collect_list_output(
    scripts: Vec<(String, String)>,
    global_scripts: Vec<(String, String)>,
) -> ListOutput {
    ListOutput {
        scripts: scripts.into_iter().map(ScriptEntry::from).collect(),
        global_scripts: global_scripts.into_iter().map(ScriptEntry::from).collect(),
        libraries: sol_std::SolStandardLibrary::ALL
            .iter()
            .map(|library| format!("@sol/{}", library.name()))
            .collect(),
        globals: sol_std::SolStandardGlobal::ALL
            .iter()
            .map(|global| global.name().to_string())
            .collect(),
    }
}

impl From<(String, String)> for ScriptEntry {
    fn from((name, description): (String, String)) -> Self {
        Self { name, description }
    }
}

/// Renders the human-readable listing.
///
/// The script sections keep their original shape (`> name  - description`);
/// the standard library and global sections follow them.
pub fn render_list_output(output: &ListOutput) -> Result<String> {
    let mut buffer = String::new();

    if !output.scripts.is_empty() {
        if output.global_scripts.is_empty() {
            write!(&mut buffer, "Available scripts:")?;
        } else {
            write!(&mut buffer, "Available scripts in current directory:")?;
        }
        write_entries(&mut buffer, &output.scripts)?;
    }

    if !output.global_scripts.is_empty() {
        write!(&mut buffer, "Available global scripts:")?;
        write_entries(&mut buffer, &output.global_scripts)?;
    }

    if output.scripts.is_empty() && output.global_scripts.is_empty() {
        writeln!(&mut buffer, "No scripts found.")?;
    }

    if !output.libraries.is_empty() {
        write!(&mut buffer, "Available standard libraries:")?;
        write_entries(
            &mut buffer,
            &output
                .libraries
                .iter()
                .map(|name| ScriptEntry {
                    name: name.clone(),
                    description: String::new(),
                })
                .collect::<Vec<_>>(),
        )?;
    }

    if !output.globals.is_empty() {
        write!(&mut buffer, "Available standard globals:")?;
        write_entries(
            &mut buffer,
            &output
                .globals
                .iter()
                .map(|name| ScriptEntry {
                    name: name.clone(),
                    description: String::new(),
                })
                .collect::<Vec<_>>(),
        )?;
    }

    Ok(buffer)
}

fn write_entries(buffer: &mut String, entries: &[ScriptEntry]) -> Result<()> {
    let pairs = entries
        .iter()
        .map(|entry| (entry.name.clone(), entry.description.clone()))
        .collect();
    write_sol_scripts_list(buffer, pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_output() -> ListOutput {
        collect_list_output(
            vec![("hello".to_string(), "Says hello".to_string())],
            vec![("global_tool".to_string(), String::new())],
        )
    }

    #[test]
    fn human_output_keeps_script_shape_and_adds_stdlib() {
        let rendered = render_list_output(&sample_output()).unwrap();
        assert!(rendered.contains("Available scripts in current directory:"));
        assert!(rendered.contains(">  hello"));
        assert!(rendered.contains("Says hello"));
        assert!(rendered.contains("Available global scripts:"));
        assert!(rendered.contains(">  global_tool"));
        assert!(rendered.contains("Available standard libraries:"));
        assert!(rendered.contains(">  @sol/fs"));
        assert!(rendered.contains("Available standard globals:"));
        assert!(rendered.contains(">  require"));
    }

    #[test]
    fn human_output_reports_missing_scripts_but_still_lists_stdlib() {
        let output = collect_list_output(Vec::new(), Vec::new());
        let rendered = render_list_output(&output).unwrap();
        assert!(rendered.contains("No scripts found."));
        assert!(rendered.contains("Available standard libraries:"));
    }

    #[test]
    fn json_output_has_stable_field_names() {
        let json = serde_json::to_value(sample_output()).unwrap();
        assert_eq!(json["scripts"][0]["name"], "hello");
        assert_eq!(json["scripts"][0]["description"], "Says hello");
        assert_eq!(json["globalScripts"][0]["name"], "global_tool");
        assert!(
            json["libraries"]
                .as_array()
                .unwrap()
                .contains(&serde_json::Value::String("@sol/net".into()))
        );
        assert!(
            json["globals"]
                .as_array()
                .unwrap()
                .contains(&serde_json::Value::String("_G".into()))
        );
    }

    #[test]
    fn script_entry_converts_from_name_description_pair() {
        let entry = ScriptEntry::from(("name".to_string(), "desc".to_string()));
        assert_eq!(entry.name, "name");
        assert_eq!(entry.description, "desc");
    }
}
