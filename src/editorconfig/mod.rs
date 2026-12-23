//! `.editorconfig` files: what a project says about the indentation and the ends of the files
//! in it, read as the EditorConfig specification (editorconfig.org) says.
//!
//! The files of the folders above a file are read from the nearest up to the one with
//! `root = true` (or the top of the file system), farthest first, so a nearer file and a later
//! section win. What this reads: `indent_style`, `indent_size`, `tab_width`,
//! `trim_trailing_whitespace` and `insert_final_newline`. `end_of_line` and `charset` are kept
//! as written, for when the editor can act on them.
//!
//! A value of `.editorconfig` beats the user's settings for the files it names: the project
//! says how its files are, the user's settings are for the files it does not say it for.

mod glob;

use std::path::{Path, PathBuf};

use glob::Glob;

/// The name of the file.
const FILE_NAME: &str = ".editorconfig";

/// How wide a level of indentation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndentSize {
    /// That many columns.
    Width(usize),
    /// A tab character's width (`indent_size = tab`).
    Tab,
}

/// What `indent_style` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    Tab,
    Space,
}

/// What the `.editorconfig` files say about one file; `None` is "not said".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Properties {
    pub(crate) indent_style: Option<Style>,
    pub(crate) indent_size: Option<IndentSize>,
    pub(crate) tab_width: Option<usize>,
    pub(crate) trim_trailing_whitespace: Option<bool>,
    pub(crate) insert_final_newline: Option<bool>,
    /// `lf`, `crlf` or `cr`, as written (lower case).
    pub(crate) end_of_line: Option<String>,
    /// `latin1`, `utf-8`, `utf-8-bom`, `utf-16be` or `utf-16le`, as written (lower case).
    pub(crate) charset: Option<String>,
}

impl Properties {
    /// What is said about the file at `path`, from the `.editorconfig` files above it.
    /// Nothing is said for a file that is not on disk under a folder with one.
    pub(crate) fn for_file(path: &Path) -> Self {
        // A relative path is looked up from where the editor was started, as far up as that goes.
        let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let Some(folder) = path.parent() else {
            return Self::default();
        };
        let mut files = Vec::new();
        for dir in folder.ancestors() {
            let Ok(text) = std::fs::read_to_string(dir.join(FILE_NAME)) else {
                continue;
            };
            let file = EditorConfig::parse(&text);
            let is_root = file.root;
            files.push((dir.to_path_buf(), file));
            if is_root {
                break;
            }
        }
        Self::resolved(path, files.iter().rev().map(|(dir, file)| (dir, file)))
    }

    /// What `files` (farthest first, each with the folder it is in) say about `path`.
    pub(crate) fn resolved<'a>(
        path: &Path,
        files: impl Iterator<Item = (&'a PathBuf, &'a EditorConfig)>,
    ) -> Self {
        let mut properties = Self::default();
        for (dir, file) in files {
            let Ok(relative) = path.strip_prefix(dir) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            for section in &file.sections {
                if section.glob.matches(&relative) {
                    for (key, value) in &section.pairs {
                        properties.set(key, value);
                    }
                }
            }
        }
        properties
    }

    /// Takes in one `key = value` of a section; a later one wins, `unset` takes the
    /// property back to not said, and a value that is not one of the key's is ignored.
    fn set(&mut self, key: &str, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        let unset = value == "unset";
        match key {
            "indent_style" => match value.as_str() {
                "tab" => self.indent_style = Some(Style::Tab),
                "space" => self.indent_style = Some(Style::Space),
                _ if unset => self.indent_style = None,
                _ => {}
            },
            "indent_size" => match value.as_str() {
                "tab" => self.indent_size = Some(IndentSize::Tab),
                _ if unset => self.indent_size = None,
                number => {
                    if let Ok(width @ 1..) = number.parse::<usize>() {
                        self.indent_size = Some(IndentSize::Width(width));
                    }
                }
            },
            "tab_width" => match value.parse::<usize>() {
                Ok(width @ 1..) => self.tab_width = Some(width),
                _ if unset => self.tab_width = None,
                _ => {}
            },
            "trim_trailing_whitespace" => set_flag(&mut self.trim_trailing_whitespace, &value),
            "insert_final_newline" => set_flag(&mut self.insert_final_newline, &value),
            "end_of_line" => set_word(&mut self.end_of_line, value, &["lf", "crlf", "cr"]),
            "charset" => set_word(
                &mut self.charset,
                value,
                &["latin1", "utf-8", "utf-8-bom", "utf-16be", "utf-16le"],
            ),
            _ => {}
        }
    }

    /// How many columns a tab character is, if the files say: `tab_width`, or else the
    /// width of `indent_size`.
    pub(crate) fn tab_columns(&self) -> Option<usize> {
        self.tab_width.or(match self.indent_size {
            Some(IndentSize::Width(width)) => Some(width),
            _ => None,
        })
    }

    /// How many columns a level of spaces is, if the files say: `indent_size`, or when it
    /// is `tab` (or only `indent_style = space` was said), `tab_width`.
    pub(crate) fn level_columns(&self) -> Option<usize> {
        match self.indent_size {
            Some(IndentSize::Width(width)) => Some(width),
            Some(IndentSize::Tab) => self.tab_width,
            None => None,
        }
    }

    /// Whether the files say anything about indentation.
    pub(crate) fn says_indentation(&self) -> bool {
        self.indent_style.is_some() || self.indent_size.is_some()
    }
}

fn set_flag(slot: &mut Option<bool>, value: &str) {
    match value {
        "true" => *slot = Some(true),
        "false" => *slot = Some(false),
        "unset" => *slot = None,
        _ => {}
    }
}

fn set_word(slot: &mut Option<String>, value: String, allowed: &[&str]) {
    if value == "unset" {
        *slot = None;
    } else if allowed.contains(&value.as_str()) {
        *slot = Some(value);
    }
}

/// One `.editorconfig` file as it was read.
#[derive(Debug, Default)]
pub(crate) struct EditorConfig {
    /// `root = true` before the first section: the search for more files stops here.
    root: bool,
    sections: Vec<Section>,
}

#[derive(Debug)]
struct Section {
    glob: Glob,
    /// The `key = value` pairs of the section, keys lower case, in file order.
    pairs: Vec<(String, String)>,
}

impl EditorConfig {
    /// Reads the text of a file. A line that is not a comment, a section or a pair is
    /// skipped, and so is a section whose glob cannot be read.
    pub(crate) fn parse(text: &str) -> Self {
        let mut file = Self::default();
        let mut open = false;
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some(header) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                // A header that cannot be read is skipped with the pairs under it.
                match Glob::new(header) {
                    Some(glob) => {
                        file.sections.push(Section {
                            glob,
                            pairs: Vec::new(),
                        });
                        open = true;
                    }
                    None => open = false,
                }
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            if let Some(section) = file.sections.last_mut().filter(|_| open) {
                section.pairs.push((key, value.to_owned()));
            } else if file.sections.is_empty() && key == "root" {
                file.root = value.eq_ignore_ascii_case("true");
            }
        }
        file
    }
}

#[cfg(test)]
mod tests;
