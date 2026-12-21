//! Pure-Rust glob matching, exposed as `regex.glob.match(pattern, path)`.
//!
//! Supported syntax:
//!
//! - `*` -- zero or more characters, never crossing a path separator
//! - `**` -- zero or more characters, crossing path separators
//! - `**/` -- zero or more complete path segments (so `a/**/b` matches `a/b`)
//! - `?` -- exactly one character, never a path separator
//! - `[abc]`, `[a-z]`, `[!abc]`, `[^abc]` -- character classes
//! - `{a,b}` -- alternation, nestable
//!
//! Both `/` and `\` are treated as path separators, so Windows paths match
//! without normalisation by the caller. There is no escape character; use a
//! character class (`[*]`) to match a literal metacharacter.
//!
//! Patterns with more than [`MAX_BRACE_ALTERNATIVES`] brace expansions are
//! cut off at the limit, keeping matching bounded on adversarial input.

use mlua::prelude::*;

/// Upper bound on the number of expanded alternatives a single pattern
/// may produce before brace matching gives up.
pub const MAX_BRACE_ALTERNATIVES: usize = 1024;

/**
    Matches a path against a glob pattern.

    See the module documentation for the supported syntax.
*/
#[must_use]
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern = normalize_separators(pattern);
    let path = normalize_separators(path);
    let path = path.chars().collect::<Vec<_>>();
    let mut expanded = Vec::new();
    expand_braces(&pattern, &mut expanded);
    expanded
        .iter()
        .any(|alternative| match_tokens(&tokenize(alternative), &path))
}

pub fn match_glob(_: &Lua, (pattern, path): (String, String)) -> LuaResult<bool> {
    Ok(glob_match(&pattern, &path))
}

fn normalize_separators(path: &str) -> String {
    path.replace('\\', "/")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClassItem {
    Char(char),
    Range(char, char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GlobClass {
    negated: bool,
    items: Vec<ClassItem>,
}

impl GlobClass {
    fn matches(&self, c: char) -> bool {
        let hit = self.items.iter().any(|item| match *item {
            ClassItem::Char(x) => x == c,
            ClassItem::Range(lo, hi) => lo <= c && c <= hi,
        });
        hit != self.negated
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GlobToken {
    Literal(char),
    AnyChar,
    Star,
    DoubleStar,
    DoubleStarSlash,
    Class(GlobClass),
}

fn tokenize(pattern: &str) -> Vec<GlobToken> {
    let chars = pattern.chars().collect::<Vec<_>>();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if chars.get(i + 1) == Some(&'*') {
                    i += 2;
                    while chars.get(i) == Some(&'*') {
                        i += 1;
                    }
                    if chars.get(i) == Some(&'/') {
                        tokens.push(GlobToken::DoubleStarSlash);
                        i += 1;
                    } else {
                        tokens.push(GlobToken::DoubleStar);
                    }
                } else {
                    tokens.push(GlobToken::Star);
                    i += 1;
                }
            }
            '?' => {
                tokens.push(GlobToken::AnyChar);
                i += 1;
            }
            '[' => match parse_class(&chars, i) {
                Some((class, next)) => {
                    tokens.push(GlobToken::Class(class));
                    i = next;
                }
                None => {
                    tokens.push(GlobToken::Literal('['));
                    i += 1;
                }
            },
            c => {
                tokens.push(GlobToken::Literal(c));
                i += 1;
            }
        }
    }
    tokens
}

/// Parses a character class starting at `start` (which must be `[`).
/// Returns the class and the index just past the closing `]`, or `None`
/// when the class is unterminated -- the caller then treats `[` literally.
fn parse_class(chars: &[char], start: usize) -> Option<(GlobClass, usize)> {
    let mut i = start + 1;
    let mut negated = false;
    if chars.get(i) == Some(&'!') || chars.get(i) == Some(&'^') {
        negated = true;
        i += 1;
    }
    let mut items = Vec::new();
    // A `]` right after the opening (or negation) is a literal, not the end.
    if chars.get(i) == Some(&']') {
        items.push(ClassItem::Char(']'));
        i += 1;
    }
    while i < chars.len() {
        if chars[i] == ']' {
            return Some((GlobClass { negated, items }, i + 1));
        }
        let lo = chars[i];
        if chars.get(i + 1) == Some(&'-') && chars.get(i + 2).is_some_and(|&hi| hi != ']') {
            items.push(ClassItem::Range(lo, chars[i + 2]));
            i += 3;
        } else {
            items.push(ClassItem::Char(lo));
            i += 1;
        }
    }
    None
}

/// Dynamic-programming match over tokens and characters.
///
/// `prev[j]` is true when the pattern prefix processed so far matches the
/// first `j` path characters; each token folds that row into the next one,
/// so the cost is `O(tokens * path length)` and never exponential.
fn match_tokens(tokens: &[GlobToken], path: &[char]) -> bool {
    let len = path.len();
    let mut prev = vec![false; len + 1];
    prev[0] = true;
    let mut next = vec![false; len + 1];

    for token in tokens {
        next.fill(false);
        match token {
            GlobToken::Literal(expected) => {
                for j in 0..len {
                    if prev[j] && path[j] == *expected {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::AnyChar => {
                for j in 0..len {
                    if prev[j] && path[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::Class(class) => {
                for j in 0..len {
                    if prev[j] && class.matches(path[j]) {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::Star => {
                for j in 0..=len {
                    if prev[j] {
                        next[j] = true;
                    }
                    if j > 0 && next[j - 1] && path[j - 1] != '/' {
                        next[j] = true;
                    }
                }
            }
            GlobToken::DoubleStar => {
                let mut seen = false;
                for j in 0..=len {
                    seen |= prev[j];
                    next[j] = seen;
                }
            }
            GlobToken::DoubleStarSlash => {
                // Zero segments, or any prefix that ends on a separator.
                let mut seen = false;
                for j in 0..=len {
                    seen |= prev[j];
                    next[j] = prev[j] || (j > 0 && path[j - 1] == '/' && seen);
                }
            }
        }
        std::mem::swap(&mut prev, &mut next);
    }

    prev[len]
}

fn expand_braces(pattern: &str, out: &mut Vec<String>) {
    if out.len() >= MAX_BRACE_ALTERNATIVES {
        return;
    }
    let Some((start, end, alternatives)) = find_brace_group(pattern) else {
        out.push(pattern.to_string());
        return;
    };
    // A lone `{abc}` with nothing to choose between stays literal, matching
    // the usual shell behaviour; nested braces are still expanded.
    if alternatives.len() == 1 && !alternatives[0].contains('{') {
        out.push(pattern.to_string());
        return;
    }
    let prefix = &pattern[..start];
    let suffix = &pattern[end + 1..];
    for alternative in alternatives {
        if out.len() >= MAX_BRACE_ALTERNATIVES {
            return;
        }
        expand_braces(&format!("{prefix}{alternative}{suffix}"), out);
    }
}

/// Finds the first top-level brace group, returning its byte range and the
/// comma-separated alternatives inside it.
fn find_brace_group(pattern: &str) -> Option<(usize, usize, Vec<String>)> {
    let bytes = pattern.as_bytes();
    let mut open = None;
    let mut depth = 0usize;
    for (i, b) in bytes.iter().enumerate() {
        match b {
            b'{' => {
                if open.is_none() {
                    open = Some(i);
                }
                depth += 1;
            }
            b'}' if open.is_some() => {
                depth -= 1;
                if depth == 0 {
                    let open = open?;
                    let alternatives = split_top_level(&pattern[open + 1..i]);
                    return Some((open, i, alternatives));
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level(inner: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut in_class = false;
    for c in inner.chars() {
        match c {
            '{' => {
                depth += 1;
                current.push(c);
            }
            '}' => {
                depth = depth.saturating_sub(1);
                current.push(c);
            }
            '[' => {
                in_class = true;
                current.push(c);
            }
            ']' => {
                in_class = false;
                current.push(c);
            }
            ',' if depth == 0 && !in_class => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    parts.push(current);
    parts
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    fn matches(pattern: &str, path: &str) -> bool {
        glob_match(pattern, path)
    }

    #[test]
    fn literal_patterns() {
        assert!(matches("foo/bar.txt", "foo/bar.txt"));
        assert!(!matches("foo/bar.txt", "foo/baz.txt"));
        assert!(matches("", ""));
        assert!(!matches("", "x"));
    }

    #[test]
    fn single_star_does_not_cross_separators() {
        assert!(matches("*.lua", "init.lua"));
        assert!(matches("src/*.lua", "src/init.lua"));
        assert!(!matches("src/*.lua", "src/nested/init.lua"));
        assert!(matches("foo*", "foo"));
        assert!(matches("foo*", "foobar"));
        assert!(!matches("foo*", "foo/bar"));
        assert!(matches("*", ""));
    }

    #[test]
    fn double_star_crosses_separators() {
        assert!(matches("**.lua", "nested/dir/init.lua"));
        assert!(matches("src/**", "src/a/b/c"));
        assert!(matches("**", "anything/at/all"));
        assert!(matches("**", ""));
        assert!(!matches("src/**", "other/a"));
    }

    #[test]
    fn double_star_slash_matches_zero_or_more_segments() {
        assert!(matches("**/*.lua", "init.lua"));
        assert!(matches("**/*.lua", "a/init.lua"));
        assert!(matches("**/*.lua", "a/b/c/init.lua"));
        assert!(matches("a/**/b", "a/b"));
        assert!(matches("a/**/b", "a/x/b"));
        assert!(matches("a/**/b", "a/x/y/b"));
        assert!(!matches("a/**/b", "a/xb"));
        assert!(!matches("a/**/b", "a/x/y/c"));
    }

    #[test]
    fn question_mark_is_one_non_separator() {
        assert!(matches("?.lua", "a.lua"));
        assert!(!matches("?.lua", "ab.lua"));
        assert!(!matches("?.lua", "/.lua"));
        assert!(matches("a?c", "abc"));
    }

    #[test]
    fn character_classes() {
        assert!(matches("[abc].txt", "a.txt"));
        assert!(matches("[abc].txt", "c.txt"));
        assert!(!matches("[abc].txt", "d.txt"));
        assert!(matches("[a-z][0-9]", "q7"));
        assert!(!matches("[a-z][0-9]", "Q7"));
        assert!(matches("[!0-9].txt", "a.txt"));
        assert!(!matches("[!0-9].txt", "7.txt"));
        assert!(matches("[^0-9].txt", "a.txt"));
        assert!(matches("[]].txt", "].txt"));
        assert!(matches("[*].txt", "*.txt"));
        // Unterminated class is a literal `[`.
        assert!(matches("[abc", "[abc"));
    }

    #[test]
    fn brace_alternation() {
        assert!(matches("*.{lua,luau}", "init.lua"));
        assert!(matches("*.{lua,luau}", "init.luau"));
        assert!(!matches("*.{lua,luau}", "init.rs"));
        assert!(matches("{foo,bar}/baz", "foo/baz"));
        assert!(matches("{foo,bar}/baz", "bar/baz"));
        assert!(!matches("{foo,bar}/baz", "qux/baz"));
        assert!(matches("{a,{b,c}}", "c"));
        assert!(matches("{a,{b,c}}", "a"));
        // A brace group with a single alternative stays literal.
        assert!(matches("{abc}", "{abc}"));
        assert!(!matches("{abc}", "abc"));
    }

    #[test]
    fn separators_are_normalised() {
        assert!(matches(r"src\*.lua", "src/init.lua"));
        assert!(matches("src/*.lua", r"src\init.lua"));
        assert!(matches(r"C:\work\**\*.txt", r"C:\work\a\b\out.txt"));
        assert!(matches("a/**/b", "a\\x\\b"));
    }

    #[test]
    fn combined_patterns() {
        assert!(matches("src/**/[!_]*.{lua,luau}", "src/a/b/init.lua"));
        assert!(!matches("src/**/[!_]*.{lua,luau}", "src/a/_private.lua"));
    }
}
