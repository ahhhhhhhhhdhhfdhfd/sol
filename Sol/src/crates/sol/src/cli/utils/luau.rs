//! Minimal Luau source scanner shared by the REPL and the bundler.
//!
//! The CLI needs to reason about Luau source without depending on the full
//! parser: the REPL wants to know whether a block is still open, and the
//! bundler wants to find `require("...")` calls outside of comments and
//! string literals. This scanner walks the source once, masks everything
//! that is not code, and records the string literals it found.
//!
//! All indices here are *char* indices (not byte offsets), so callers can
//! slice `source.chars()` with them directly. The masked source has exactly
//! the same number of chars as the input, with newlines preserved.

/// A string literal found in the source, short or long bracket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringSpan {
    /// Char index of the opening quote / long bracket.
    pub start: usize,
    /// Char index one past the closing quote / long bracket.
    pub end: usize,
    /// Char index where the literal contents start.
    pub content_start: usize,
    /// Char index where the literal contents end.
    pub content_end: usize,
}

/// The result of scanning a Luau source string.
#[derive(Debug, Clone, Default)]
pub struct ScannedSource {
    /// Source with comments and string literals replaced by spaces.
    /// Newlines are preserved, so line structure is unchanged.
    pub masked: String,
    /// Every string literal, in source order.
    pub strings: Vec<StringSpan>,
    /// Whether the source ends inside a string or a long comment.
    pub unterminated: bool,
}

/// Scans Luau source, masking comments and string literals.
pub fn scan_source(source: &str) -> ScannedSource {
    let chars: Vec<char> = source.chars().collect();
    let mut masked = String::with_capacity(source.len());
    let mut strings = Vec::new();
    let mut unterminated = false;

    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];

        // Line comment, long comment, or minus operator
        if c == '-' && chars.get(i + 1) == Some(&'-') {
            // Keep one space per comment char so masked indices stay aligned
            masked.push(' ');
            masked.push(' ');
            i += 2;
            if let Some(level) = long_bracket_level(&chars, i) {
                let (end, closed) = find_long_bracket_end(&chars, i, level);
                push_masked(&mut masked, &chars[i..end]);
                unterminated |= !closed;
                i = end;
            } else {
                while i < chars.len() && chars[i] != '\n' {
                    masked.push(' ');
                    i += 1;
                }
            }
            continue;
        }

        // Short string literal
        if c == '"' || c == '\'' {
            let start = i;
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                match chars[i] {
                    '\\' => i += 2,
                    '\n' => break,
                    ch if ch == c => {
                        i += 1;
                        closed = true;
                        break;
                    }
                    _ => i += 1,
                }
            }
            let end = i.min(chars.len());
            let content_end = if closed { end - 1 } else { end };
            push_masked(&mut masked, &chars[start..end]);
            strings.push(StringSpan {
                start,
                end,
                content_start: start + 1,
                content_end,
            });
            unterminated |= !closed;
            continue;
        }

        // Long string literal
        if c == '['
            && let Some(level) = long_bracket_level(&chars, i)
        {
            let start = i;
            let (end, closed) = find_long_bracket_end(&chars, i, level);
            let content_start = i + 2 + level;
            let content_end = if closed { end - 2 - level } else { end };
            push_masked(&mut masked, &chars[start..end]);
            strings.push(StringSpan {
                start,
                end,
                content_start,
                content_end,
            });
            unterminated |= !closed;
            i = end;
            continue;
        }

        masked.push(c);
        i += 1;
    }

    ScannedSource {
        masked,
        strings,
        unterminated,
    }
}

/// One stack entry per open Luau block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Function,
    If,
    Loop,
    Do,
    Repeat,
}

/// Returns whether the given source is missing a closing `end` / `until`,
/// an unterminated string, or an unterminated long comment.
///
/// This is a heuristic on top of [`scan_source`], not a parser: it tracks
/// block keywords (`function`, `if`, `for`, `while`, `do`, `repeat` against
/// `end`, `until`) and treats Luau's if-then-else *expressions* as
/// expressions, not blocks. Anything it misses (a trailing operator, an
/// open paren) is caught by the runtime reporting incomplete input.
pub fn is_incomplete_input(source: &str) -> bool {
    let scanned = scan_source(source);
    if scanned.unterminated {
        return true;
    }

    let chars: Vec<char> = scanned.masked.chars().collect();
    let mut stack: Vec<BlockKind> = Vec::new();
    let mut previous: Option<String> = None;

    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if is_ident_start(c) {
            let start = i;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            match word.as_str() {
                "function" => stack.push(BlockKind::Function),
                "if" => {
                    if !is_expression_position(previous.as_deref()) {
                        stack.push(BlockKind::If);
                    }
                }
                "for" | "while" => stack.push(BlockKind::Loop),
                "do" => {
                    // `for ... do` / `while ... do` share the loop's `end`
                    if !matches!(stack.last(), Some(BlockKind::Loop)) {
                        stack.push(BlockKind::Do);
                    }
                }
                "repeat" => stack.push(BlockKind::Repeat),
                "end" => {
                    let _ = stack.pop();
                }
                "until" => {
                    if matches!(stack.last(), Some(BlockKind::Repeat)) {
                        let _ = stack.pop();
                    }
                }
                _ => {}
            }
            previous = Some(word);
            continue;
        }
        previous = Some(c.to_string());
        i += 1;
    }

    !stack.is_empty()
}

fn is_expression_position(previous: Option<&str>) -> bool {
    matches!(
        previous,
        Some(
            "=" | "("
                | "["
                | "{"
                | ","
                | "return"
                | "+"
                | "-"
                | "*"
                | "/"
                | "//"
                | "%"
                | "^"
                | ".."
                | "=="
                | "~="
                | "<"
                | ">"
                | "<="
                | ">="
                | "and"
                | "or"
                | "not"
                | "#"
                | ":"
        )
    )
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii()
}

fn push_masked(out: &mut String, chars: &[char]) {
    for c in chars {
        out.push(if *c == '\n' { '\n' } else { ' ' });
    }
}

fn long_bracket_level(chars: &[char], start: usize) -> Option<usize> {
    if chars.get(start) != Some(&'[') {
        return None;
    }
    let mut level = 0;
    let mut i = start + 1;
    while chars.get(i) == Some(&'=') {
        level += 1;
        i += 1;
    }
    (chars.get(i) == Some(&'[')).then_some(level)
}

fn find_long_bracket_end(chars: &[char], start: usize, level: usize) -> (usize, bool) {
    let mut i = start + 2 + level;
    while i < chars.len() {
        if chars[i] == ']' {
            let mut j = i + 1;
            let mut seen = 0;
            while seen < level && chars.get(j) == Some(&'=') {
                seen += 1;
                j += 1;
            }
            if seen == level && chars.get(j) == Some(&']') {
                return (j + 1, true);
            }
        }
        i += 1;
    }
    (chars.len(), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_strings_and_comments() {
        let source = "local a = \"end\" -- end\nlocal b = [[if]] --[[ while ]] return 1";
        let scanned = scan_source(source);
        assert_eq!(scanned.masked.chars().count(), source.chars().count());
        assert!(!scanned.masked.contains("end"));
        assert!(!scanned.masked.contains("if"));
        assert!(!scanned.masked.contains("while"));
        assert!(scanned.masked.contains("local a ="));
        assert!(scanned.masked.contains("return 1"));
        assert_eq!(scanned.strings.len(), 2);
        assert!(!scanned.unterminated);
    }

    #[test]
    fn records_string_contents() {
        let source = "require(\"./util\") and require([[./other]])";
        let scanned = scan_source(source);
        let contents: Vec<String> = scanned
            .strings
            .iter()
            .map(|span| {
                source
                    .chars()
                    .skip(span.content_start)
                    .take(span.content_end - span.content_start)
                    .collect()
            })
            .collect();
        assert_eq!(contents, vec!["./util".to_string(), "./other".to_string()]);
    }

    #[test]
    fn detects_unterminated_constructs() {
        assert!(scan_source("local s = \"abc").unterminated);
        assert!(scan_source("local s = [[abc").unterminated);
        assert!(scan_source("--[[ abc").unterminated);
        assert!(!scan_source("local s = \"abc\"").unterminated);
        assert!(!scan_source("--[[ abc ]] local x = 1").unterminated);
    }

    #[test]
    fn detects_incomplete_blocks() {
        assert!(is_incomplete_input("if true then"));
        assert!(is_incomplete_input("for i = 1, 10 do"));
        assert!(is_incomplete_input("while true do"));
        assert!(is_incomplete_input("repeat"));
        assert!(is_incomplete_input("function f()"));
        assert!(is_incomplete_input("do"));
        assert!(is_incomplete_input("if a then if b then"));

        assert!(!is_incomplete_input("if true then end"));
        assert!(!is_incomplete_input("for i = 1, 10 do end"));
        assert!(!is_incomplete_input("function f() end"));
        assert!(!is_incomplete_input("repeat until true"));
        assert!(!is_incomplete_input("local x = 1"));
        assert!(!is_incomplete_input(
            "print(\"unterminated is caught elsewhere\")"
        ));
    }

    #[test]
    fn if_expressions_do_not_open_blocks() {
        assert!(!is_incomplete_input("local x = if a then 1 else 2"));
        assert!(!is_incomplete_input(
            "local x = if a then 1 elseif b then 2 else 3"
        ));
        assert!(!is_incomplete_input("return if a then 1 else 2"));
        assert!(!is_incomplete_input(
            "if a then local x = if b then 1 else 2 end"
        ));
        assert!(is_incomplete_input(
            "if a then local x = if b then 1 else 2"
        ));
    }

    #[test]
    fn keywords_inside_strings_and_comments_do_not_count() {
        assert!(!is_incomplete_input("local s = \"if then function do\""));
        assert!(!is_incomplete_input("-- if then\nlocal x = 1"));
        assert!(!is_incomplete_input("--[[ if then ]] local x = 1"));
        assert!(is_incomplete_input("--[[ if then"));
    }
}
