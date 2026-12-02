//! The file that overrides the detected run configurations and adds commands of its own:
//! `.trcode/launch.toml` in the project.
//!
//! ```toml
//! [[run]]                      # changes a detected target; only what is named changes
//! target = "trcode:bin:trcode"
//! args = ["--recent"]
//! env = { RUST_LOG = "debug" }
//! cwd = "demo"
//! release = true
//!
//! [[run]]                      # a command of its own (nothing goes through a shell)
//! name = "Dev server"
//! command = "npm"
//! args = ["run", "dev"]
//!
//! [[run]]                      # opens a file with the system's program for it, no terminal
//! name = "Preview"
//! open = "${file}"             # the file of the active tab; a path is from the project
//!                              # (${file} and ${workspaceFolder} also work in args, env, cwd)
//! ```
//!
//! A `[[debug]]` entry changes how a file is debugged by the plugin that debugs files of its
//! kind (see [`DebugEntry`]): arguments, variables, the folder, settings of the adapter that the
//! plugin allows, and which plugin when two debug the same files.
//!
//! ```toml
//! [[debug]]
//! file = "tools/*.py"          # a path from the project, or a glob
//! args = ["--fast"]
//! env = { MODE = "test" }
//! cwd = "tools"
//! debugger = "python-debug"    # which plugin, when more than one debugs these files
//! settings = { justMyCode = false }   # only the keys the plugin's manifest lists
//! ```
//!
//! A problem in one entry is said and the entry is left out; the rest still count.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;

use serde::Deserialize;

use crate::target::TargetId;

/// Where the file is, from the root of the project.
pub const FILE: &str = ".trcode/launch.toml";

/// What a new `.trcode/launch.toml` starts with: examples, all commented out, so a file that
/// was only made changes nothing.
pub const TEMPLATE: &str = r#"# Run configurations of this project: what F5 starts (ctrl+k r chooses).
# The entries of cargo's binaries and examples need nothing here; this file changes them
# and adds others. Nothing goes through a shell.

# Opens the file of the active tab with the system's program for it (a browser for .html),
# without a terminal tab. `${file}` and `${workspaceFolder}` stand for the file of the active tab and the project folder.
# [[run]]
# name = "Preview"
# open = "${file}"

# Changes a binary or an example cargo found (only what is named changes).
# [[run]]
# target = "package:bin:name"
# args = ["--flag"]
# env = { RUST_LOG = "debug" }
# release = true

# A command of its own.
# [[run]]
# name = "Dev server"
# command = "npm"
# args = ["run", "dev"]
# cwd = "web"

# How a file is debugged by the plugin that debugs files of its kind (Python, Go, ...): `file` is a
# path from the project or a glob (`*`, `**`, `?`); `settings` only takes the keys that plugin lists;
# `debugger` names the plugin when two debug the same files. (A cargo program takes its arguments from
# its `[[run]]` entry above.)
# [[debug]]
# file = "tools/*.py"
# args = ["--fast"]
# env = { MODE = "test" }
# cwd = "tools"
# debugger = "python-debug"
# settings = { justMyCode = false }
"#;

/// Something wrong in the file, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The `[[run]]` (or `[[debug]]`) entry it is about, counted from 1; none for the file as a
    /// whole.
    entry: Option<usize>,
    /// The entry is a `[[debug]]` one.
    debug: bool,
    message: String,
}

impl Problem {
    pub(crate) fn of_entry(entry: usize, message: impl Into<String>) -> Self {
        Self {
            entry: Some(entry),
            debug: false,
            message: message.into(),
        }
    }

    fn of_debug_entry(entry: usize, message: impl Into<String>) -> Self {
        Self {
            entry: Some(entry),
            debug: true,
            message: message.into(),
        }
    }

    fn of_file(message: impl Into<String>) -> Self {
        Self {
            entry: None,
            debug: false,
            message: message.into(),
        }
    }

    pub fn entry(&self) -> Option<usize> {
        self.entry
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.entry {
            Some(entry) if self.debug => {
                write!(formatter, "debug entry {entry}: {}", self.message)
            }
            Some(entry) => write!(formatter, "entry {entry}: {}", self.message),
            None => formatter.write_str(&self.message),
        }
    }
}

/// What an entry that names a target changes; what is `None` is left as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Patch {
    pub(crate) name: Option<String>,
    pub(crate) args: Option<Vec<String>>,
    pub(crate) env: Option<BTreeMap<String, String>>,
    pub(crate) cwd: Option<String>,
    pub(crate) release: Option<bool>,
}

/// One entry of the file that is fine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileEntry {
    /// Changes the detected target.
    Override { target: TargetId, patch: Patch },
    /// A file or a path opened with the system's program for it.
    Open { name: String, target: String },
    /// A command of its own.
    Command {
        name: String,
        program: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        cwd: Option<String>,
    },
}

/// What the file says: the entries that are fine, each with its number in the file, and what
/// is wrong with the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchFile {
    entries: Vec<(usize, FileEntry)>,
    debug: Vec<DebugEntry>,
    problems: Vec<Problem>,
}

impl LaunchFile {
    /// Reads `.trcode/launch.toml` of the project at `root`. A project without the file has
    /// no entries and no problem; a file that cannot be read is a problem.
    pub fn load(root: &Path) -> Self {
        let path = root.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => Self {
                problems: vec![Problem::of_file(format!(
                    "{} could not be read: {error}",
                    path.display()
                ))],
                ..Self::default()
            },
        }
    }

    /// Reads the text of the file.
    pub fn parse(text: &str) -> Self {
        let table: toml::Table = match text.parse() {
            Ok(table) => table,
            Err(error) => {
                let problem = Problem::of_file(format!("{FILE} is not valid TOML: {error}"));
                return Self {
                    problems: vec![problem],
                    ..Self::default()
                };
            }
        };
        let mut file = Self::default();
        match table.get("run") {
            None => {}
            Some(toml::Value::Array(items)) => {
                for (at, item) in items.iter().enumerate() {
                    let number = at + 1;
                    match read_entry(item) {
                        Ok(entry) => file.entries.push((number, entry)),
                        Err(message) => file.problems.push(Problem::of_entry(number, message)),
                    }
                }
            }
            Some(_) => file.problems.push(Problem::of_file(
                "`run` must be a list of `[[run]]` tables".to_owned(),
            )),
        }
        match table.get("debug") {
            None => {}
            Some(toml::Value::Array(items)) => {
                for (at, item) in items.iter().enumerate() {
                    let number = at + 1;
                    match read_debug_entry(number, item) {
                        Ok(entry) => file.debug.push(entry),
                        Err(message) => {
                            file.problems.push(Problem::of_debug_entry(number, message))
                        }
                    }
                }
            }
            Some(_) => file.problems.push(Problem::of_file(
                "`debug` must be a list of `[[debug]]` tables".to_owned(),
            )),
        }
        file
    }

    /// The `[[debug]]` entries that are fine, in the order of the file.
    pub fn debug_entries(&self) -> &[DebugEntry] {
        &self.debug
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    pub(crate) fn entries(&self) -> &[(usize, FileEntry)] {
        &self.entries
    }
}

/// An entry as written, before it is known to make sense.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    target: Option<String>,
    name: Option<String>,
    command: Option<String>,
    args: Option<Vec<String>>,
    env: Option<BTreeMap<String, String>>,
    cwd: Option<String>,
    release: Option<bool>,
    open: Option<String>,
}

fn read_entry(item: &toml::Value) -> Result<FileEntry, String> {
    let raw: RawEntry = item
        .clone()
        .try_into()
        .map_err(|error: toml::de::Error| error.message().to_owned())?;
    if let Some(target) = raw.open {
        let others = [
            ("target", raw.target.is_some()),
            ("command", raw.command.is_some()),
            ("args", raw.args.is_some()),
            ("env", raw.env.is_some()),
            ("cwd", raw.cwd.is_some()),
            ("release", raw.release.is_some()),
        ];
        if let Some((key, _)) = others.iter().find(|(_, given)| *given) {
            return Err(format!("an entry with `open` has no `{key}`"));
        }
        return open_of(raw.name, target);
    }
    match (raw.target, raw.command) {
        (Some(_), Some(_)) => Err("an entry has a `target` or a `command`, not both".to_owned()),
        (Some(target), None) => override_of(
            &target,
            Patch {
                name: raw.name,
                args: raw.args,
                env: raw.env,
                cwd: raw.cwd,
                release: raw.release,
            },
        ),
        (None, Some(program)) => {
            command_of(raw.name, program, raw.args, raw.env, raw.cwd, raw.release)
        }
        (None, None) => Err("an entry needs a `target` (to change a detected one), a \
             `command` (to add one) or an `open` (to open a file)"
            .to_owned()),
    }
}

fn override_of(target: &str, patch: Patch) -> Result<FileEntry, String> {
    let target: TargetId = target.parse().map_err(|error| format!("{error}"))?;
    if patch.name.as_deref() == Some("") {
        return Err("`name` is empty".to_owned());
    }
    check_placeholders(texts_of(
        patch.args.as_deref(),
        patch.env.as_ref(),
        patch.cwd.as_deref(),
    ))?;
    Ok(FileEntry::Override { target, patch })
}

fn command_of(
    name: Option<String>,
    program: String,
    args: Option<Vec<String>>,
    env: Option<BTreeMap<String, String>>,
    cwd: Option<String>,
    release: Option<bool>,
) -> Result<FileEntry, String> {
    let Some(name) = name.filter(|name| !name.is_empty()) else {
        return Err("a command needs a `name`".to_owned());
    };
    if program.is_empty() {
        return Err("`command` is empty".to_owned());
    }
    if release.is_some() {
        return Err("`release` is for a target, not a command".to_owned());
    }
    check_placeholders(texts_of(args.as_deref(), env.as_ref(), cwd.as_deref()))?;
    Ok(FileEntry::Command {
        name,
        program,
        args: args.unwrap_or_default(),
        env: env.unwrap_or_default(),
        cwd,
    })
}

fn open_of(name: Option<String>, target: String) -> Result<FileEntry, String> {
    let Some(name) = name.filter(|name| !name.is_empty()) else {
        return Err("an `open` entry needs a `name`".to_owned());
    };
    if target.is_empty() {
        return Err("`open` is empty".to_owned());
    }
    check_placeholders([target.as_str()])?;
    Ok(FileEntry::Open { name, target })
}

/// The placeholders a value of the file may have.
pub const PLACEHOLDERS: [&str; 2] = ["${file}", "${workspaceFolder}"];

/// The first `${...}` in `text` that is not one of the `PLACEHOLDERS`.
fn unknown_placeholder(text: &str) -> Option<&str> {
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let after = &rest[start..];
        let end = after.find('}').map_or(after.len(), |at| at + 1);
        if !PLACEHOLDERS.contains(&&after[..end]) {
            return Some(&after[..end]);
        }
        rest = &after[end..];
    }
    None
}

/// Why a value of the entry cannot be used: it has a `${...}` that is not known.
fn check_placeholders<'a>(texts: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    for text in texts {
        if let Some(unknown) = unknown_placeholder(text) {
            return Err(format!(
                "`{unknown}` is not known; only `${{file}}` and `${{workspaceFolder}}` are"
            ));
        }
    }
    Ok(())
}

/// Every text of an entry that may have placeholders: arguments, variable values, folder.
fn texts_of<'a>(
    args: Option<&'a [String]>,
    env: Option<&'a BTreeMap<String, String>>,
    cwd: Option<&'a str>,
) -> impl Iterator<Item = &'a str> {
    let args = args.into_iter().flatten().map(String::as_str);
    let env = env
        .into_iter()
        .flat_map(|env| env.values().map(String::as_str));
    args.chain(env).chain(cwd)
}

/// What the placeholders stand for when something is run.
#[derive(Debug, Clone, Copy)]
pub struct Places<'a> {
    /// The file of the active tab; none when it is untitled.
    pub file: Option<&'a str>,
    /// The project's folder.
    pub workspace_folder: &'a str,
}

/// `${file}` was used and there is no file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoFile;

/// `text` with the placeholders replaced; `NoFile` when it has `${file}` and there is no
/// file.
pub fn expand(text: &str, places: &Places<'_>) -> Result<String, NoFile> {
    let text = text.replace("${workspaceFolder}", places.workspace_folder);
    if !text.contains("${file}") {
        return Ok(text);
    }
    let file = places.file.ok_or(NoFile)?;
    Ok(text.replace("${file}", file))
}

/// How a file is debugged, from a `[[debug]]` entry: it applies to the files its `file` names, and
/// the first entry that does is the one that counts. Everything it sets goes to the plugin that
/// debugs files of the kind (`args`, `env` and `cwd` as its run configuration, the placeholders
/// filled in), or is kept to what the plugin's manifest allows (`settings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugEntry {
    /// Which entry of the file it is, counted from 1.
    pub number: usize,
    /// The files it is for: a path from the project, or a glob (see [`glob_matches`]).
    pub file: String,
    pub args: Option<Vec<String>>,
    pub env: Option<BTreeMap<String, String>>,
    pub cwd: Option<String>,
    /// The plugin that debugs these files, when more than one could.
    pub debugger: Option<String>,
    /// Settings of the adapter that replace the ones the plugin gives.
    pub settings: serde_json::Map<String, serde_json::Value>,
}

impl DebugEntry {
    /// Whether the entry is for `file`, a path from the root of the project with `/`.
    pub fn is_for(&self, file: &str) -> bool {
        glob_matches(&self.file, file)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDebugEntry {
    file: Option<String>,
    args: Option<Vec<String>>,
    env: Option<BTreeMap<String, String>>,
    cwd: Option<String>,
    debugger: Option<String>,
    settings: Option<toml::Table>,
}

fn read_debug_entry(number: usize, item: &toml::Value) -> Result<DebugEntry, String> {
    let raw: RawDebugEntry = item
        .clone()
        .try_into()
        .map_err(|error: toml::de::Error| error.message().to_owned())?;
    let Some(file) = raw.file.filter(|file| !file.is_empty()) else {
        return Err("a `[[debug]]` entry needs a `file`".to_owned());
    };
    if file.starts_with('/') || file.contains('\\') || file.split('/').any(|part| part == "..") {
        return Err(format!(
            "`file` is a path from the project with `/` (or a glob), not `{file}`"
        ));
    }
    if let Some(id) = &raw.debugger {
        let good = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !good {
            return Err(format!(
                "`debugger` is the id of a plugin (lower case letters, digits, `-` and `_`), not `{id}`"
            ));
        }
    }
    check_placeholders(texts_of(
        raw.args.as_deref(),
        raw.env.as_ref(),
        raw.cwd.as_deref(),
    ))?;
    let settings = match raw.settings {
        None => serde_json::Map::new(),
        Some(table) => match serde_json::to_value(toml::Value::Table(table)) {
            Ok(serde_json::Value::Object(map)) => map,
            _ => return Err("`settings` is a table".to_owned()),
        },
    };
    Ok(DebugEntry {
        number,
        file,
        args: raw.args,
        env: raw.env,
        cwd: raw.cwd,
        debugger: raw.debugger,
        settings,
    })
}

/// Whether `path` (from the root of a project, with `/`) is what `pattern` names: a path that is
/// the same, or a glob where `*` is any text inside one part of the path, `**` is any text, parts
/// included (and `**/` may match nothing: `a/**/b` is `a/b` too), and `?` is one character that is
/// not `/`. Case matters. The work is the length of the pattern times the length of the path, however
/// many stars there are (the file is a project's, and may be a stranger's).
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let tokens = glob_tokens(pattern);
    let path: Vec<char> = path.chars().collect();
    // reachable[t][i]: the first `t` tokens can match the first `i` characters of the path.
    let mut reachable = vec![vec![false; path.len() + 1]; tokens.len() + 1];
    reachable[0][0] = true;
    for (t, token) in tokens.iter().enumerate() {
        for i in 0..=path.len() {
            if !reachable[t][i] {
                continue;
            }
            match token {
                Glob::Char(c) => {
                    if path.get(i) == Some(c) {
                        reachable[t + 1][i + 1] = true;
                    }
                }
                Glob::One => {
                    if path.get(i).is_some_and(|c| *c != '/') {
                        reachable[t + 1][i + 1] = true;
                    }
                }
                Glob::Part => {
                    reachable[t + 1][i] = true;
                    let mut end = i;
                    while path.get(end).is_some_and(|c| *c != '/') {
                        end += 1;
                        reachable[t + 1][end] = true;
                    }
                }
                Glob::Any => {
                    for slot in &mut reachable[t + 1][i..] {
                        *slot = true;
                    }
                }
                Glob::AnyParts => {
                    // Nothing, or any text that ends in a `/`.
                    reachable[t + 1][i] = true;
                    for end in i..path.len() {
                        if path[end] == '/' {
                            reachable[t + 1][end + 1] = true;
                        }
                    }
                }
            }
        }
    }
    reachable[tokens.len()][path.len()]
}

/// One piece of a glob.
enum Glob {
    Char(char),
    /// `?`
    One,
    /// `*`: any text without a `/`.
    Part,
    /// `**`: any text.
    Any,
    /// `**/`: nothing, or any text that ends in `/`.
    AnyParts,
}

fn glob_tokens(pattern: &str) -> Vec<Glob> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        match chars[at] {
            '*' if chars.get(at + 1) == Some(&'*') && chars.get(at + 2) == Some(&'/') => {
                tokens.push(Glob::AnyParts);
                at += 3;
            }
            '*' if chars.get(at + 1) == Some(&'*') => {
                tokens.push(Glob::Any);
                at += 2;
            }
            '*' => {
                tokens.push(Glob::Part);
                at += 1;
            }
            '?' => {
                tokens.push(Glob::One);
                at += 1;
            }
            c => {
                tokens.push(Glob::Char(c));
                at += 1;
            }
        }
    }
    tokens
}
