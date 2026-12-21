//! Minimal TOML subset used by `sol.toml`.
//!
//! The `sol` crate only depends on `serde_json`, so instead of pulling in a
//! full TOML implementation this module parses exactly what a Sol manifest
//! needs:
//!
//! - `[section]` and `[section.sub]` headers (bare or quoted keys)
//! - `key = value` pairs with bare or quoted keys
//! - basic strings (`"..."` with `\\`, `\"`, `\n`, `\t`, `\r` escapes),
//!   literal strings (`'...'`), booleans, integers, and single-line inline
//!   tables (`{ version = "1.0.0" }`)
//! - `#` comments and blank lines
//!
//! Everything else (arrays, multi-line strings, floats, dates, dotted keys,
//! `\uXXXX` escapes) is rejected with a line-numbered error. Duplicate keys
//! are tolerated and the last one wins when queried, which keeps hand-edited
//! manifests with a repeated `[dependencies]` section working.

use std::fmt;

use thiserror::Error;

/// Name of the package manifest at the project root.
pub const MANIFEST_FILE: &str = "sol.toml";
/// Entry point written by `sol init`.
pub const DEFAULT_ENTRY: &str = "src/main.luau";
/// Initial package version written by `sol init`.
pub const DEFAULT_VERSION: &str = "0.1.0";

/// Errors from parsing or editing a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ManifestError {
    #[error("sol.toml line {line}: {message}")]
    Parse { line: usize, message: String },
    #[error(
        "dependency '{0}' must be a version string or an inline table with a 'version' key"
    )]
    DependencyShape(String),
}

fn parse_error(line: usize, message: impl Into<String>) -> ManifestError {
    ManifestError::Parse {
        line,
        message: message.into(),
    }
}

/// A parsed TOML document, keeping entries in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TomlDocument {
    entries: Vec<TomlEntry>,
}

/// One `key = value` pair, with the section it appeared under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlEntry {
    pub section: Vec<String>,
    pub key: String,
    pub value: TomlValue,
}

/// A value from the supported TOML subset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TomlValue {
    String(String),
    Boolean(bool),
    Integer(i64),
    Table(Vec<(String, TomlValue)>),
}

impl TomlValue {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }
}

impl TomlDocument {
    /// Parses the supported TOML subset, see the module docs.
    pub fn parse(input: &str) -> Result<Self, ManifestError> {
        let mut document = Self::default();
        let mut section: Vec<String> = Vec::new();

        for (index, raw_line) in input.lines().enumerate() {
            let line_number = index + 1;
            let line = raw_line.trim();

            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if line.starts_with('[') {
                let header = strip_comment(line).trim();
                let Some(inner) = header
                    .strip_prefix('[')
                    .and_then(|rest| rest.strip_suffix(']'))
                else {
                    return Err(parse_error(
                        line_number,
                        "section header is missing a closing `]`",
                    ));
                };
                section = parse_section_name(inner)
                    .map_err(|message| parse_error(line_number, message))?;
                continue;
            }

            let (key, value) = split_once_outside_quotes(line, '=')
                .ok_or_else(|| parse_error(line_number, "expected `key = value`"))?;
            let key = parse_key(key.trim()).map_err(|message| parse_error(line_number, message))?;
            let value = parse_value(strip_comment(value).trim())
                .map_err(|message| parse_error(line_number, message))?;

            document.entries.push(TomlEntry {
                section: section.clone(),
                key,
                value,
            });
        }

        Ok(document)
    }

    /// Returns a string value at `section.key`, if present.
    pub fn get_string(&self, section: &[&str], key: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.key == key && section_matches(&entry.section, section))
            .and_then(|entry| entry.value.as_str())
    }

    /// Collects `[dependencies]` entries as `(name, version requirement)`.
    pub fn dependencies(&self) -> Result<Vec<(String, String)>, ManifestError> {
        let mut dependencies: Vec<(String, String)> = Vec::new();

        for entry in &self.entries {
            if !section_matches(&entry.section, &["dependencies"]) {
                continue;
            }

            let requirement = match &entry.value {
                TomlValue::String(value) => value.clone(),
                TomlValue::Table(fields) => fields
                    .iter()
                    .find(|field| field.0 == "version")
                    .and_then(|(_, value)| value.as_str())
                    .map(str::to_string)
                    .ok_or_else(|| ManifestError::DependencyShape(entry.key.clone()))?,
                _ => return Err(ManifestError::DependencyShape(entry.key.clone())),
            };

            // Last declaration wins, matching TOML's duplicate-key leniency.
            if let Some(existing) = dependencies
                .iter_mut()
                .find(|existing| existing.0 == entry.key)
            {
                existing.1 = requirement;
            } else {
                dependencies.push((entry.key.clone(), requirement));
            }
        }

        Ok(dependencies)
    }
}

impl fmt::Display for TomlDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut current_section: Option<&[String]> = None;

        for entry in &self.entries {
            if current_section != Some(entry.section.as_slice()) {
                if !entry.section.is_empty() {
                    writeln!(f, "[{}]", entry.section.join("."))?;
                }
                current_section = Some(&entry.section);
            }
            writeln!(f, "{} = {}", format_key(&entry.key), entry.value)?;
        }

        Ok(())
    }
}

impl fmt::Display for TomlValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::String(value) => write!(f, "\"{}\"", escape_basic(value)),
            Self::Boolean(value) => write!(f, "{value}"),
            Self::Integer(value) => write!(f, "{value}"),
            Self::Table(fields) => {
                write!(f, "{{ ")?;
                for (index, (key, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} = {value}", format_key(key))?;
                }
                write!(f, " }}")
            }
        }
    }
}

fn section_matches(section: &[String], expected: &[&str]) -> bool {
    section.len() == expected.len()
        && section
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.as_str() == *expected)
}

/// Cuts a line at the first `#` that is not inside a string.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, character) in line.char_indices() {
        match quote {
            Some(active) => {
                if escaped {
                    escaped = false;
                } else if character == '\\' && active == '"' {
                    escaped = true;
                } else if character == active {
                    quote = None;
                }
            }
            None => {
                if character == '"' || character == '\'' {
                    quote = Some(character);
                } else if character == '#' {
                    return &line[..index];
                }
            }
        }
    }

    line
}

/// Splits at the first `separator` that is not inside a string.
fn split_once_outside_quotes(input: &str, separator: char) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, character) in input.char_indices() {
        match quote {
            Some(active) => {
                if escaped {
                    escaped = false;
                } else if character == '\\' && active == '"' {
                    escaped = true;
                } else if character == active {
                    quote = None;
                }
            }
            None => {
                if character == '"' || character == '\'' {
                    quote = Some(character);
                } else if character == separator {
                    return Some((&input[..index], &input[index + separator.len_utf8()..]));
                }
            }
        }
    }

    None
}

fn parse_section_name(inner: &str) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let mut rest = inner.trim();

    while !rest.is_empty() {
        let (part, remaining) = split_once_outside_quotes(rest, '.').unwrap_or((rest, ""));
        let part = part.trim();
        if part.is_empty() {
            return Err(String::from("section header contains an empty key"));
        }
        parts.push(parse_key(part)?);
        rest = remaining.trim();
    }

    if parts.is_empty() {
        return Err(String::from("section header is empty"));
    }

    Ok(parts)
}

fn parse_key(key: &str) -> Result<String, String> {
    if key.is_empty() {
        return Err(String::from("key is empty"));
    }
    if key.starts_with('"') {
        let (value, rest) = parse_basic_string(key)?;
        if !rest.trim().is_empty() {
            return Err(format!("unexpected input after quoted key: `{}`", rest.trim()));
        }
        return Ok(value);
    }
    if key.starts_with('\'') {
        let (value, rest) = parse_literal_string(key)?;
        if !rest.trim().is_empty() {
            return Err(format!("unexpected input after quoted key: `{}`", rest.trim()));
        }
        return Ok(value);
    }
    if key.contains('.') {
        return Err(format!(
            "dotted keys are not supported (`{key}`); put the key under its own `[section]`"
        ));
    }
    if key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Ok(key.to_string())
    } else {
        Err(format!("invalid bare key `{key}`"))
    }
}

fn parse_value(input: &str) -> Result<TomlValue, String> {
    let (value, rest) = parse_value_prefix(input)?;
    if rest.trim().is_empty() {
        Ok(value)
    } else {
        Err(format!("unexpected trailing input `{}`", rest.trim()))
    }
}

fn parse_value_prefix(input: &str) -> Result<(TomlValue, &str), String> {
    let input = input.trim_start();

    if input.starts_with('"') {
        let (value, rest) = parse_basic_string(input)?;
        return Ok((TomlValue::String(value), rest));
    }
    if input.starts_with('\'') {
        let (value, rest) = parse_literal_string(input)?;
        return Ok((TomlValue::String(value), rest));
    }
    if input.starts_with('{') {
        let (fields, rest) = parse_inline_table(input)?;
        return Ok((TomlValue::Table(fields), rest));
    }
    if input.starts_with('[') {
        return Err(String::from("arrays are not supported in sol.toml"));
    }

    let end = input
        .find(|c: char| c == ',' || c == '}' || c == '#')
        .unwrap_or(input.len());
    let token = input[..end].trim();
    let rest = &input[end..];

    match token {
        "true" => Ok((TomlValue::Boolean(true), rest)),
        "false" => Ok((TomlValue::Boolean(false), rest)),
        _ => match token.parse::<i64>() {
            Ok(value) => Ok((TomlValue::Integer(value), rest)),
            Err(_) => Err(format!("unsupported value `{token}`")),
        },
    }
}

fn parse_basic_string(input: &str) -> Result<(String, &str), String> {
    let mut characters = input.char_indices();
    if !matches!(characters.next(), Some((_, '"'))) {
        return Err(String::from("expected a basic string"));
    }

    let mut out = String::new();
    while let Some((index, character)) = characters.next() {
        match character {
            '"' => return Ok((out, &input[index + 1..])),
            '\\' => {
                let Some((_, escaped)) = characters.next() else {
                    return Err(String::from("unfinished escape sequence"));
                };
                match escaped {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    other => {
                        return Err(format!(
                            "unsupported escape `\\{other}` (only \\\\, \\\", \\n, \\t and \\r)"
                        ));
                    }
                }
            }
            character => out.push(character),
        }
    }

    Err(String::from("unterminated string"))
}

fn parse_literal_string(input: &str) -> Result<(String, &str), String> {
    let Some(rest) = input.strip_prefix('\'') else {
        return Err(String::from("expected a literal string"));
    };
    match rest.find('\'') {
        Some(end) => Ok((rest[..end].to_string(), &rest[end + 1..])),
        None => Err(String::from("unterminated literal string")),
    }
}

fn parse_inline_table(input: &str) -> Result<(Vec<(String, TomlValue)>, &str), String> {
    let rest = input
        .strip_prefix('{')
        .ok_or_else(|| String::from("expected an inline table"))?;
    let mut rest = rest.trim_start();
    let mut fields = Vec::new();

    if let Some(after) = rest.strip_prefix('}') {
        return Ok((fields, after));
    }

    loop {
        let (key, after_key) = split_once_outside_quotes(rest, '=')
            .ok_or_else(|| String::from("expected `key = value` in inline table"))?;
        let key = parse_key(key.trim())?;
        let (value, after_value) = parse_value_prefix(after_key.trim_start())?;
        fields.push((key, value));

        rest = after_value.trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after.trim_start();
            continue;
        }
        if let Some(after) = rest.strip_prefix('}') {
            return Ok((fields, after));
        }
        return Err(String::from("expected `,` or `}` in inline table"));
    }
}

fn format_key(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if bare {
        key.to_string()
    } else {
        format!("\"{}\"", escape_basic(key))
    }
}

fn escape_basic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            character => out.push(character),
        }
    }
    out
}

/// Parsed view of `sol.toml` used by the package commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub dependencies: Vec<(String, String)>,
}

impl Manifest {
    /// Parses a manifest, filling missing `[package]` fields with defaults.
    pub fn parse(contents: &str) -> Result<Self, ManifestError> {
        let document = TomlDocument::parse(contents)?;
        Ok(Self {
            name: document
                .get_string(&["package"], "name")
                .unwrap_or("package")
                .to_string(),
            version: document
                .get_string(&["package"], "version")
                .unwrap_or("0.0.0")
                .to_string(),
            entry: document
                .get_string(&["package"], "entry")
                .unwrap_or(DEFAULT_ENTRY)
                .to_string(),
            dependencies: document.dependencies()?,
        })
    }

    /// Renders a complete manifest file.
    pub fn render(&self) -> String {
        let dependencies = self
            .dependencies
            .iter()
            .map(|(name, requirement)| format!("{name} = \"{requirement}\"\n"))
            .collect::<String>();

        format!(
            "# Sol package manifest\n\
            \n\
            [package]\n\
            name = \"{name}\"\n\
            version = \"{version}\"\n\
            entry = \"{entry}\"\n\
            \n\
            [dependencies]\n\
            {dependencies}",
            name = escape_basic(&self.name),
            version = escape_basic(&self.version),
            entry = escape_basic(&self.entry),
        )
    }
}

/// Adds `name = "<requirement>"` under `[dependencies]`, replacing an
/// existing entry for the same package and preserving everything else.
pub fn upsert_dependency(contents: &str, name: &str, requirement: &str) -> String {
    let mut lines: Vec<String> = contents.lines().map(str::to_string).collect();
    let mut section: Vec<String> = Vec::new();
    let mut header_index: Option<usize> = None;
    let mut last_entry_index: Option<usize> = None;
    let new_line = format!("{name} = \"{requirement}\"");

    let mut replace_index: Option<usize> = None;

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(inner) = trimmed.strip_prefix('[')
            && let Some(inner) = inner.strip_suffix(']')
        {
            section = inner
                .split('.')
                .map(|part| part.trim().trim_matches('"').to_string())
                .collect();
            if section.len() == 1 && section[0] == "dependencies" && header_index.is_none() {
                header_index = Some(index);
            }
            continue;
        }
        if section.len() == 1
            && section[0] == "dependencies"
            && let Some((key, _)) = parse_assignment(trimmed)
        {
            if key == name {
                replace_index = Some(index);
                break;
            }
            last_entry_index = Some(index);
        }
    }

    if let Some(index) = replace_index {
        lines[index] = new_line;
        let mut out = lines.join("\n");
        out.push('\n');
        return out;
    }

    if let Some(header) = header_index {
        let insert_at = last_entry_index.map_or(header + 1, |index| index + 1);
        lines.insert(insert_at, new_line);
    } else {
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(String::from("[dependencies]"));
        lines.push(new_line);
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Removes `name` from `[dependencies]`, returning `None` if it was absent.
pub fn remove_dependency(contents: &str, name: &str) -> Option<String> {
    let mut section: Vec<String> = Vec::new();
    let mut removed = false;
    let mut kept: Vec<&str> = Vec::new();

    for line in contents.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#')
            && let Some(inner) = trimmed.strip_prefix('[')
            && let Some(inner) = inner.strip_suffix(']')
        {
            section = inner
                .split('.')
                .map(|part| part.trim().trim_matches('"').to_string())
                .collect();
            kept.push(line);
            continue;
        }
        if section.len() == 1
            && section[0] == "dependencies"
            && let Some((key, _)) = parse_assignment(trimmed)
            && key == name
        {
            removed = true;
            continue;
        }
        kept.push(line);
    }

    if !removed {
        return None;
    }

    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Some(out)
}

fn parse_assignment(line: &str) -> Option<(String, String)> {
    let (key, value) = split_once_outside_quotes(line, '=')?;
    let key = parse_key(key.trim()).ok()?;
    Some((key, value.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
# A sample manifest
[package]
name = "sample"
version = "1.2.3"
entry = "src/main.luau"

[dependencies]
alpha = "1.0.0"
beta = { version = "2.0.0" }
"quoted key" = '3.4.5' # trailing comment
"#;

    #[test]
    fn parses_package_fields() {
        let manifest = Manifest::parse(SAMPLE).unwrap();
        assert_eq!(manifest.name, "sample");
        assert_eq!(manifest.version, "1.2.3");
        assert_eq!(manifest.entry, "src/main.luau");
    }

    #[test]
    fn parses_dependencies_in_all_supported_shapes() {
        let manifest = Manifest::parse(SAMPLE).unwrap();
        assert_eq!(
            manifest.dependencies,
            vec![
                (String::from("alpha"), String::from("1.0.0")),
                (String::from("beta"), String::from("2.0.0")),
                (String::from("quoted key"), String::from("3.4.5")),
            ]
        );
    }

    #[test]
    fn missing_package_fields_fall_back_to_defaults() {
        let manifest = Manifest::parse("[dependencies]\nfoo = \"1.0.0\"\n").unwrap();
        assert_eq!(manifest.name, "package");
        assert_eq!(manifest.version, "0.0.0");
        assert_eq!(manifest.entry, DEFAULT_ENTRY);
    }

    #[test]
    fn last_duplicate_dependency_wins() {
        let manifest = Manifest::parse(
            "[dependencies]\nfoo = \"1.0.0\"\n\n[dependencies]\nfoo = \"2.0.0\"\n",
        )
        .unwrap();
        assert_eq!(
            manifest.dependencies,
            vec![(String::from("foo"), String::from("2.0.0"))]
        );
    }

    #[test]
    fn rejects_unsupported_values_with_line_numbers() {
        let error = TomlDocument::parse("[package]\nname = [1, 2]\n").unwrap_err();
        match error {
            ManifestError::Parse { line, message } => {
                assert_eq!(line, 2);
                assert!(message.contains("arrays"), "{message}");
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn rejects_unterminated_strings() {
        assert!(TomlDocument::parse("[package]\nname = \"oops\n").is_err());
    }

    #[test]
    fn rejects_dotted_keys() {
        let error = TomlDocument::parse("package.name = \"x\"\n").unwrap_err();
        assert!(error.to_string().contains("dotted keys"), "{error}");
    }

    #[test]
    fn rejects_bad_dependency_shape() {
        let error = Manifest::parse("[dependencies]\nfoo = 12\n").unwrap_err();
        assert_eq!(error, ManifestError::DependencyShape(String::from("foo")));
    }

    #[test]
    fn document_round_trips_through_display() {
        let document = TomlDocument::parse(SAMPLE).unwrap();
        let rendered = document.to_string();
        assert_eq!(TomlDocument::parse(&rendered).unwrap(), document);
    }

    #[test]
    fn manifest_round_trips_through_render() {
        let manifest = Manifest {
            name: String::from("demo"),
            version: String::from("0.1.0"),
            entry: String::from("src/main.luau"),
            dependencies: vec![(String::from("foo"), String::from("1.0.0"))],
        };
        assert_eq!(Manifest::parse(&manifest.render()).unwrap(), manifest);
    }

    #[test]
    fn upsert_replaces_existing_dependency() {
        let edited = upsert_dependency(SAMPLE, "alpha", "9.9.9");
        assert!(edited.contains("alpha = \"9.9.9\""));
        assert!(!edited.contains("alpha = \"1.0.0\""));
        // Other content is untouched.
        assert!(edited.contains("beta = { version = \"2.0.0\" }"));
        assert!(edited.contains("# A sample manifest"));
    }

    #[test]
    fn upsert_adds_to_existing_section() {
        let edited = upsert_dependency(SAMPLE, "gamma", "0.5.0");
        let manifest = Manifest::parse(&edited).unwrap();
        assert!(manifest
            .dependencies
            .contains(&(String::from("gamma"), String::from("0.5.0"))));
        assert_eq!(manifest.dependencies.len(), 4);
    }

    #[test]
    fn upsert_appends_missing_section() {
        let edited = upsert_dependency("[package]\nname = \"x\"\n", "foo", "1.0.0");
        let manifest = Manifest::parse(&edited).unwrap();
        assert_eq!(
            manifest.dependencies,
            vec![(String::from("foo"), String::from("1.0.0"))]
        );
    }

    #[test]
    fn remove_drops_only_the_named_dependency() {
        let edited = remove_dependency(SAMPLE, "beta").unwrap();
        let manifest = Manifest::parse(&edited).unwrap();
        let names: Vec<&str> = manifest
            .dependencies
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha", "quoted key"]);
        assert!(edited.contains("[package]"));
    }

    #[test]
    fn remove_returns_none_for_unknown_dependency() {
        assert!(remove_dependency(SAMPLE, "missing").is_none());
    }
}
