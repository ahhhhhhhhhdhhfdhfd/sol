use std::path::{Component, Path, PathBuf};

/**
    Joins any number of path segments, inserting the platform separator
    only where a segment does not already carry one.

    Empty segments are ignored. An absolute later segment does not reset
    the result the way `PathBuf::push` would - this is string-style joining,
    matching `path.join` in other scripting runtimes.
*/
pub fn join(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts {
        if part.is_empty() {
            continue;
        }
        if out.is_empty() {
            out.push_str(part);
            continue;
        }
        let has_sep = out.ends_with(std::path::MAIN_SEPARATOR) || out.ends_with('/');
        let starts_sep = part.starts_with(std::path::MAIN_SEPARATOR) || part.starts_with('/');
        if has_sep && starts_sep {
            out.pop();
        } else if !has_sep && !starts_sep {
            out.push(std::path::MAIN_SEPARATOR);
        }
        out.push_str(part);
    }
    out
}

/**
    Lexically normalizes a path - resolves `.` and `..`, collapses repeated
    separators, and preserves the root/prefix. Touches no filesystem, so a
    path that does not exist normalizes fine.
*/
pub fn normalize(path: &str) -> String {
    let path = Path::new(path);
    let mut prefix: Option<Component<'_>> = None;
    let mut rooted = false;
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();

    for component in path.components() {
        match component {
            Component::Prefix(_) => prefix = Some(component),
            Component::RootDir => rooted = true,
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.pop().is_none() && !rooted {
                    parts.push(std::ffi::OsStr::new(".."));
                }
            }
            Component::Normal(part) => parts.push(part),
        }
    }

    let mut out = PathBuf::new();
    if let Some(prefix) = prefix {
        out.push(prefix.as_os_str());
    }
    if rooted {
        out.push(std::path::MAIN_SEPARATOR.to_string());
    }
    for part in parts {
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out.to_string_lossy().into_owned()
}

/**
    Makes a path absolute against the current working directory, without
    resolving symlinks or requiring the path to exist.
*/
pub fn absolute(path: &str) -> std::io::Result<String> {
    std::path::absolute(path).map(|p| p.to_string_lossy().into_owned())
}

/**
    Computes the relative path that leads from `from` to `to`, lexically.
    Both paths are normalized first; no filesystem access.
*/
pub fn relative(from: &str, to: &str) -> String {
    let from_norm = normalize(from);
    let to_norm = normalize(to);
    let from_path = Path::new(&from_norm);
    let to_path = Path::new(&to_norm);

    let from_parts: Vec<Component<'_>> = from_path.components().collect();
    let to_parts: Vec<Component<'_>> = to_path.components().collect();

    // A prefix or root difference means no relative path exists -
    // return the target unchanged rather than inventing one.
    let from_rooted = from_parts.iter().any(|c| matches!(c, Component::RootDir));
    let to_rooted = to_parts.iter().any(|c| matches!(c, Component::RootDir));
    let from_prefix = from_parts.iter().find(|c| matches!(c, Component::Prefix(_)));
    let to_prefix = to_parts.iter().find(|c| matches!(c, Component::Prefix(_)));
    if from_rooted != to_rooted || from_prefix != to_prefix {
        return to_norm;
    }

    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let mut out = PathBuf::new();
    for _ in common..from_parts.len() {
        out.push("..");
    }
    for part in &to_parts[common..] {
        out.push(part.as_os_str());
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out.to_string_lossy().into_owned()
}

/**
    Returns the extension of the final path component, including the dot,
    or an empty string when there is none. A leading dot does not count as
    an extension (`.gitignore` has no extension), matching common scripting
    runtime behavior.
*/
pub fn extname(path: &str) -> String {
    let name = match Path::new(path).file_name() {
        Some(name) => name.to_string_lossy(),
        None => return String::new(),
    };
    match name.rfind('.') {
        Some(index) if index > 0 => name[index..].to_string(),
        _ => String::new(),
    }
}

/**
    Returns the final component of a path - the file or directory name.
    Trailing separators are ignored.
*/
pub fn basename(path: &str) -> String {
    match Path::new(path).file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => String::new(),
    }
}

/**
    Returns the parent directory of a path, or `.` when there is none.
*/
pub fn dirname(path: &str) -> String {
    let path = Path::new(path);
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_string_lossy().into_owned(),
        Some(_) => ".".to_string(),
        None => {
            if path.has_root() {
                path.to_string_lossy().into_owned()
            } else {
                ".".to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sep() -> char {
        std::path::MAIN_SEPARATOR
    }

    #[test]
    fn join_inserts_one_separator() {
        let parts = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(join(&parts), format!("a{}b{}c", sep(), sep()));
    }

    #[test]
    fn join_does_not_double_separators() {
        let parts = vec![format!("a{}", sep()), format!("{}b", sep())];
        assert_eq!(join(&parts), format!("a{}b", sep()));
    }

    #[test]
    fn join_accepts_forward_slashes() {
        let parts = vec!["a/".to_string(), "/b".to_string()];
        assert_eq!(join(&parts), "a/b");
    }

    #[test]
    fn join_ignores_empty_segments() {
        let parts = vec!["a".to_string(), String::new(), "b".to_string()];
        assert_eq!(join(&parts), format!("a{}b", sep()));
    }

    #[test]
    fn normalize_resolves_dot_segments() {
        assert_eq!(normalize("a/./b/../c"), format!("a{}c", sep()));
        assert_eq!(normalize("a//b"), format!("a{}b", sep()));
    }

    #[test]
    fn normalize_keeps_leading_parents() {
        assert_eq!(normalize("../a"), format!("..{}a", sep()));
    }

    #[test]
    fn normalize_root_stays_root() {
        let normalized = normalize("/a/../../b");
        assert!(normalized.starts_with(sep()));
        assert!(normalized.ends_with('b'));
    }

    #[test]
    fn absolute_is_rooted() {
        let abs = absolute("some/relative/file.txt").unwrap();
        assert!(Path::new(&abs).is_absolute());
        assert!(abs.ends_with("file.txt"));
    }

    #[test]
    fn relative_walks_up_and_down() {
        let rel = relative("/a/b/c", "/a/d/e");
        assert_eq!(rel, format!("..{}..{}d{}e", sep(), sep(), sep()));
    }

    #[test]
    fn relative_same_path_is_dot() {
        assert_eq!(relative("/a/b", "/a/b"), ".");
    }

    #[test]
    fn relative_to_nested() {
        let rel = relative("/a", "/a/b/c");
        assert_eq!(rel, format!("b{}c", sep()));
    }

    #[test]
    fn extname_last_dot() {
        assert_eq!(extname("a/b/c.tar.gz"), ".gz");
        assert_eq!(extname("a/b/c"), "");
        assert_eq!(extname(".gitignore"), "");
        assert_eq!(extname("a.b/.hidden"), "");
    }

    #[test]
    fn basename_final_component() {
        assert_eq!(basename("a/b/c.txt"), "c.txt");
        assert_eq!(basename("a/b/"), "b");
        assert_eq!(basename("/"), "");
    }

    #[test]
    fn dirname_parent() {
        assert_eq!(dirname("a/b/c.txt"), format!("a{}b", sep()));
        assert_eq!(dirname("c.txt"), ".");
        assert_eq!(dirname("/"), sep().to_string());
    }
}
