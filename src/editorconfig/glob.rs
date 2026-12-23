//! The globs of an `.editorconfig` section header, as the EditorConfig specification has them.
//!
//! `*` is any text but `/`, `**` any text, `?` one character but `/`, `[abc]` and `[!abc]` a
//! character of a set, `{a,b}` one of the words, and `{1..3}` a whole number in a range. A
//! glob with no `/` matches the name of a file in any folder; one with a `/` is matched against
//! the path from the folder of the `.editorconfig`, and a leading `/` only says so.

use regex::Regex;

/// The widest range of `{n..m}` that is made into a list of numbers.
const MAX_RANGE: i64 = 1000;

/// A glob that was read, ready to be matched against file paths.
#[derive(Debug, Clone)]
pub(crate) struct Glob {
    regex: Regex,
    /// Whether the glob names a path (it has a `/`) and not just the name of a file.
    by_path: bool,
}

impl Glob {
    /// Reads `pattern`; `None` when it makes no sense (an unclosed `{` is taken as text, so
    /// this only fails for what cannot be turned into a pattern at all).
    pub(crate) fn new(pattern: &str) -> Option<Self> {
        let by_path = pattern.contains('/');
        let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
        let mut source = String::from("^");
        translate(&pattern.chars().collect::<Vec<_>>(), &mut source);
        source.push('$');
        Some(Self {
            regex: Regex::new(&source).ok()?,
            by_path,
        })
    }

    /// Whether the file at `relative` (forward slashes, from the folder of the
    /// `.editorconfig`) is one of the glob's.
    pub(crate) fn matches(&self, relative: &str) -> bool {
        let subject = match self.by_path {
            true => relative,
            false => relative.rsplit('/').next().unwrap_or(relative),
        };
        self.regex.is_match(subject)
    }
}

/// Writes the regular expression for `glob` onto `out`.
fn translate(glob: &[char], out: &mut String) {
    let mut at = 0;
    while at < glob.len() {
        match glob[at] {
            '\\' if at + 1 < glob.len() => {
                at += 1;
                push_literal(glob[at], out);
            }
            '*' if glob.get(at + 1) == Some(&'*') => {
                at += 1;
                out.push_str(".*");
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' => match set_end(glob, at) {
                Some(end) => {
                    write_set(&glob[at + 1..end], out);
                    at = end;
                }
                None => out.push_str("\\["),
            },
            '{' => match braces_end(glob, at) {
                Some(end) => {
                    write_braces(&glob[at + 1..end], out);
                    at = end;
                }
                None => out.push_str("\\{"),
            },
            other => push_literal(other, out),
        }
        at += 1;
    }
}

fn push_literal(c: char, out: &mut String) {
    let mut buffer = [0; 4];
    out.push_str(&regex::escape(c.encode_utf8(&mut buffer)));
}

/// The index of the `]` that closes the set opened at `open`.
fn set_end(glob: &[char], open: usize) -> Option<usize> {
    let mut at = open + 1;
    if glob.get(at) == Some(&'!') {
        at += 1;
    }
    // A `]` right after the opening is a member of the set.
    if glob.get(at) == Some(&']') {
        at += 1;
    }
    while at < glob.len() {
        match glob[at] {
            ']' => return Some(at),
            '/' => return None,
            _ => at += 1,
        }
    }
    None
}

fn write_set(members: &[char], out: &mut String) {
    out.push('[');
    let mut members = members;
    if let Some(('!', rest)) = members.split_first().map(|(first, rest)| (*first, rest)) {
        out.push('^');
        members = rest;
    }
    for &member in members {
        match member {
            '\\' | '[' | ']' | '^' | '&' | '~' => {
                out.push('\\');
                out.push(member);
            }
            other => out.push(other),
        }
    }
    out.push(']');
}

/// The index of the `}` that closes the brace opened at `open`, nested braces counted.
fn braces_end(glob: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = open;
    while at < glob.len() {
        match glob[at] {
            '\\' => at += 1,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// `{a,b,c}`, `{1..3}` or, with no comma and no range, the text with its braces.
fn write_braces(inside: &[char], out: &mut String) {
    if let Some((from, to)) = number_range(inside) {
        let numbers: Vec<String> = (from..=to).map(|n| n.to_string()).collect();
        out.push_str("(?:");
        out.push_str(&numbers.join("|"));
        out.push(')');
        return;
    }
    let words = split_words(inside);
    if words.len() < 2 {
        out.push_str("\\{");
        translate(inside, out);
        out.push_str("\\}");
        return;
    }
    out.push_str("(?:");
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            out.push('|');
        }
        translate(word, out);
    }
    out.push(')');
}

/// The words of a brace, split at the commas that are not inside a nested brace.
fn split_words(inside: &[char]) -> Vec<&[char]> {
    let mut words = Vec::new();
    let (mut depth, mut start, mut at) = (0usize, 0, 0);
    while at < inside.len() {
        match inside[at] {
            '\\' => at += 1,
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                words.push(&inside[start..at]);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    words.push(&inside[start..]);
    words
}

/// `n..m` as its two whole numbers, when the range is small enough to list.
fn number_range(inside: &[char]) -> Option<(i64, i64)> {
    let text: String = inside.iter().collect();
    let (from, to) = text.split_once("..")?;
    let (from, to): (i64, i64) = (from.parse().ok()?, to.parse().ok()?);
    let (from, to) = (from.min(to), from.max(to));
    (to - from <= MAX_RANGE).then_some((from, to))
}
