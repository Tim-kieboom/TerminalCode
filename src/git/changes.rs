//! What changed in the working tree against `HEAD`, file by file and block by block, for the
//! changes view (an excerpt tab, see `docs/design.md`). The comparison is of whole texts, so
//! what is staged and what is not do not matter: the file as it is, against the last commit.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::diff::hash_line;
use super::{Change, Entry, Git, HeadText, Kind, MAX_DIFF_BYTES, MAX_DIFF_LINES, line_blocks};

/// How many files an untracked folder is looked through for.
const MAX_FILES_IN_A_FOLDER: usize = 200;

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedFile {
    /// Where the file is (or was), from the root of the repository joined to its path.
    pub path: PathBuf,
    pub what: What,
}

/// How a file changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum What {
    /// It is in `HEAD` and still here: the lines that differ.
    Blocks {
        blocks: Vec<ChangedBlock>,
        /// How many lines the file has now.
        lines: usize,
        /// The text in `HEAD`, for the side of a split view that shows the old text.
        head: Arc<str>,
    },
    /// It is in `HEAD` under another name (`from`, and `to` now, both from the root of the
    /// repository): a staged rename, with the lines that differ from the old file (none for a
    /// rename alone).
    Renamed {
        from: PathBuf,
        to: PathBuf,
        blocks: Vec<ChangedBlock>,
        /// How many lines the file has now.
        lines: usize,
        /// The text of the old file in `HEAD`, for the side of a split view that shows it.
        head: Arc<str>,
    },
    /// `HEAD` does not have it (untracked or newly added): every line is new.
    New { lines: usize },
    /// It is gone from the disk: its text in `HEAD`, line by line.
    Deleted { old: Vec<String> },
    /// It cannot be compared, and why.
    Skipped(String),
}

/// A stretch of lines of the file as it is now that replaces a stretch of the file in `HEAD`
/// (either may be empty, not both).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedBlock {
    /// Where the new lines are, counted from 0; for a removal the empty range at the line that
    /// now follows the removed ones.
    pub new: Range<usize>,
    /// The lines of `HEAD` that are gone, without their line breaks.
    pub old: Vec<String>,
    /// The lines that took their place.
    pub added: Vec<String>,
}

/// The lines of `text`, split as the line hashes are: at `\n`, a `\r` before it dropped, and a
/// text that ends with a line break has an empty last line, as a buffer has.
pub(crate) fn split_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

/// The blocks that make `old` into `new`.
pub(crate) fn changed_blocks(old: &str, new: &str) -> Vec<ChangedBlock> {
    let (old, new) = (split_lines(old), split_lines(new));
    let hashes = |lines: &[&str]| lines.iter().map(|line| hash_line(line)).collect::<Vec<_>>();
    line_blocks(&hashes(&old), &hashes(&new))
        .into_iter()
        .map(|block| ChangedBlock {
            old: old[block.old.clone()]
                .iter()
                .map(|line| (*line).to_owned())
                .collect(),
            added: new[block.new.clone()]
                .iter()
                .map(|line| (*line).to_owned())
                .collect(),
            new: block.new,
        })
        .collect()
}

/// Compares every file of `entries` with `HEAD`. `open` has the text of the files that are open
/// in the editor (with the changes not saved yet), by path; the others are read from the disk.
/// The files come in the order of `entries`; a file that cannot be compared is [`What::Skipped`].
pub(crate) fn compare(
    git: &Git,
    root: &Path,
    entries: &[Entry],
    open: &HashMap<PathBuf, String>,
) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    for entry in entries {
        let path = root.join(&entry.path);
        if entry.change == Change::Untracked {
            files.extend(untracked(&path));
            continue;
        }
        if let (Some(original), Some(Kind::Renamed)) = (&entry.original, renamed(entry.change)) {
            // The file as it is now against the old file in `HEAD`: only what changed in the
            // move shows, and a move alone is one note.
            let against_old = compared(git, root, original, &path, open);
            if let What::Blocks {
                blocks,
                lines,
                head,
            } = against_old.what
            {
                let what = What::Renamed {
                    from: original.clone(),
                    to: entry.path.clone(),
                    blocks,
                    lines,
                    head,
                };
                files.push(ChangedFile { path, what });
                continue;
            }
            // It cannot be compared with the old file (it is gone from the disk, not text):
            // the old name is a deleted file and the new one is on its own.
            files.push(compared(git, root, original, &root.join(original), open));
        }
        files.push(compared(git, root, &entry.path, &path, open));
    }
    files.extend(unsaved_only(git, root, open, &files));
    files
}

/// The open files that git does not list (they are as in `HEAD` on the disk) but that have
/// changes not saved yet, compared with `HEAD`. A file `HEAD` does not have is not one of them:
/// git would not know it, and it may be one it ignores.
fn unsaved_only(
    git: &Git,
    root: &Path,
    open: &HashMap<PathBuf, String>,
    listed: &[ChangedFile],
) -> Vec<ChangedFile> {
    let mut paths: Vec<&PathBuf> = open.keys().collect();
    paths.sort();
    let mut files = Vec::new();
    for path in paths {
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        if listed.iter().any(|file| file.path == *path) {
            continue;
        }
        if !matches!(git.head_text(root, relative), Ok(HeadText::Text(_))) {
            continue;
        }
        let file = compared(git, root, relative, path, open);
        if matches!(&file.what, What::Blocks { blocks, .. } if !blocks.is_empty()) {
            files.push(file);
        }
    }
    files
}

fn renamed(change: Change) -> Option<Kind> {
    match change {
        Change::Tracked { staged, unstaged } => [staged, unstaged]
            .into_iter()
            .flatten()
            .find(|kind| *kind == Kind::Renamed),
        _ => None,
    }
}

/// One tracked file: its text in `HEAD` against the one now.
fn compared(
    git: &Git,
    root: &Path,
    relative: &Path,
    path: &Path,
    open: &HashMap<PathBuf, String>,
) -> ChangedFile {
    let what = what_of(git, root, relative, path, open);
    ChangedFile {
        path: path.to_path_buf(),
        what,
    }
}

fn what_of(
    git: &Git,
    root: &Path,
    relative: &Path,
    path: &Path,
    open: &HashMap<PathBuf, String>,
) -> What {
    let head = match git.head_text(root, relative) {
        Ok(HeadText::Text(text)) => Some(text),
        Ok(HeadText::NotInHead) => None,
        Ok(HeadText::NotText) => return What::Skipped("not text".to_owned()),
        Ok(HeadText::TooLarge) => return What::Skipped("too large to compare".to_owned()),
        Err(error) => return What::Skipped(error.to_string()),
    };
    let now = match open.get(path) {
        Some(text) => Some(text.clone()),
        None => match read_text(path) {
            Ok(text) => text,
            Err(reason) => return What::Skipped(reason),
        },
    };
    match (head, now) {
        (Some(old), None) => What::Deleted {
            old: split_lines(&old).into_iter().map(str::to_owned).collect(),
        },
        // Gone from both: nothing to show.
        (None, None) => What::Skipped("not on the disk and not in HEAD".to_owned()),
        (None, Some(new)) => new_file(&new),
        (Some(old), Some(new)) => {
            if split_lines(&new).len() > MAX_DIFF_LINES || new.len() > MAX_DIFF_BYTES {
                return What::Skipped("too large to compare".to_owned());
            }
            What::Blocks {
                blocks: changed_blocks(&old, &new),
                lines: split_lines(&new).len(),
                head: Arc::from(old),
            }
        }
    }
}

fn new_file(text: &str) -> What {
    What::New {
        lines: split_lines(text).len(),
    }
}

/// The text of a file on the disk: `None` when it is not there.
fn read_text(path: &Path) -> Result<Option<String>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if bytes.len() > MAX_DIFF_BYTES {
        return Err("too large to compare".to_owned());
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(Some(text)),
        _ => Err("not text".to_owned()),
    }
}

/// An untracked file, or each file of an untracked folder (git lists such a folder as one
/// entry): all new. A file that is not text is left out, as are the files past
/// [`MAX_FILES_IN_A_FOLDER`].
fn untracked(path: &Path) -> Vec<ChangedFile> {
    let mut paths = Vec::new();
    collect_files(path, &mut paths);
    paths
        .into_iter()
        .filter_map(|file| {
            let text = read_text(&file).ok()??;
            Some(ChangedFile {
                what: new_file(&text),
                path: file,
            })
        })
        .collect()
}

fn collect_files(path: &Path, into: &mut Vec<PathBuf>) {
    if into.len() >= MAX_FILES_IN_A_FOLDER {
        return;
    }
    if !path.is_dir() {
        into.push(path.to_path_buf());
        return;
    }
    let Ok(read) = std::fs::read_dir(path) else {
        return;
    };
    let mut children: Vec<PathBuf> = read.flatten().map(|child| child.path()).collect();
    children.sort();
    for child in children {
        if child.file_name().is_some_and(|name| name == ".git") {
            continue;
        }
        collect_files(&child, into);
    }
}

#[cfg(test)]
mod tests;
