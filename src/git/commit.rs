//! What one commit changed, file by file, for the commit view (an excerpt tab, see
//! `docs/design.md`): the commit against its first parent, or against the empty tree when it
//! has none. The texts come from git's objects, so the working tree plays no part.

use std::path::PathBuf;
use std::sync::Arc;

use super::changes::{ChangedFile, What, changed_blocks, split_lines};
use super::run::{failed, first_line};
use super::{Git, GitError, HeadText, MAX_DIFF_BYTES, MAX_DIFF_LINES};

/// How many files of a commit are shown; the rest is counted.
pub(crate) const MAX_FILES: usize = 200;

/// A commit and what it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommitDiff {
    /// The full hash.
    pub hash: String,
    pub subject: String,
    /// The files, in the order of their paths, at most [`MAX_FILES`].
    pub files: Vec<CommitFile>,
    /// How many files the commit changed beyond those in `files`.
    pub more: usize,
}

impl CommitDiff {
    /// The first characters of the hash, as git shortens it by default.
    pub(crate) fn short(&self) -> &str {
        self.hash.get(..7).unwrap_or(&self.hash)
    }
}

/// One file of a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommitFile {
    /// From the root of the repository.
    pub path: PathBuf,
    pub what: What,
    /// The file as the commit has it (`None` for a file the commit deleted).
    pub text: Option<Arc<str>>,
}

impl CommitFile {
    /// As the changes view takes a file, for the lines that differ.
    pub(crate) fn changed(&self) -> ChangedFile {
        ChangedFile {
            path: self.path.clone(),
            what: self.what.clone(),
        }
    }
}

/// One commit of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogEntry {
    pub hash: String,
    pub subject: String,
    pub author: String,
    /// The day, as `2026-12-21`.
    pub date: String,
}

/// How a file changed in a commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Added,
    Deleted,
    Modified,
    /// Moved from the path (and perhaps changed).
    Renamed,
    Other,
}

impl Git {
    /// `limit` commits of the log of what is checked out, newest first, from `offset`; and
    /// whether the log goes on after them. A repository with no commit has an empty log.
    pub(crate) fn log(
        &self,
        root: &std::path::Path,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<LogEntry>, bool), GitError> {
        let (skip, count) = (offset.to_string(), (limit + 1).to_string());
        let outcome = self.run(
            root,
            &[
                "log",
                "--date=short",
                "--format=%H%x1f%an%x1f%ad%x1f%s",
                "--skip",
                &skip,
                "-n",
                &count,
            ],
        )?;
        if !outcome.success {
            // 128: there is no commit yet.
            return match outcome.code {
                Some(128) => Ok((Vec::new(), false)),
                _ => Err(failed("log", first_line(&outcome.stderr))),
            };
        }
        let mut entries: Vec<LogEntry> = String::from_utf8_lossy(&outcome.stdout)
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(4, '\u{1f}');
                Some(LogEntry {
                    hash: parts.next()?.to_owned(),
                    author: parts.next()?.to_owned(),
                    date: parts.next()?.to_owned(),
                    subject: parts.next()?.to_owned(),
                })
            })
            .collect();
        let more = entries.len() > limit;
        entries.truncate(limit);
        Ok((entries, more))
    }

    /// What the commit `rev` (a hash, a branch, `HEAD~2`, ...) changed.
    pub(crate) fn commit_diff(
        &self,
        root: &std::path::Path,
        rev: &str,
    ) -> Result<CommitDiff, GitError> {
        let rev = rev.trim();
        if rev.is_empty()
            || rev.starts_with('-')
            || rev.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(failed("rev-parse", format!("`{rev}` is not a commit")));
        }
        let commit = format!("{rev}^{{commit}}");
        let resolved = self.run(root, &["rev-parse", "--verify", "--quiet", &commit])?;
        let hash = String::from_utf8_lossy(&resolved.stdout).trim().to_owned();
        if !resolved.success || hash.is_empty() {
            return Err(failed("rev-parse", format!("`{rev}` is not a commit")));
        }

        let subject = self.run(root, &["log", "-1", "--format=%s", &hash])?;
        let subject = match subject.success {
            true => String::from_utf8_lossy(&subject.stdout).trim().to_owned(),
            false => return Err(failed("log", first_line(&subject.stderr))),
        };
        // The first parent: what a merge brought in is what it is compared with.
        let parents = self.run(root, &["rev-list", "--parents", "-n", "1", &hash])?;
        let parent = String::from_utf8_lossy(&parents.stdout)
            .split_whitespace()
            .nth(1)
            .map(str::to_owned);

        let mut args = vec![
            "diff-tree",
            "-r",
            "--name-status",
            "-z",
            "-M",
            "--no-commit-id",
        ];
        match &parent {
            Some(parent) => args.extend([parent.as_str(), hash.as_str()]),
            None => args.extend(["--root", hash.as_str()]),
        }
        let listed = self.run(root, &args)?;
        if !listed.success {
            return Err(failed("diff-tree", first_line(&listed.stderr)));
        }
        let changes = parse_name_status(&listed.stdout);
        let more = changes.len().saturating_sub(MAX_FILES);
        let files = changes
            .into_iter()
            .take(MAX_FILES)
            .map(|change| self.commit_file(root, &hash, parent.as_deref(), change))
            .collect();
        Ok(CommitDiff {
            hash,
            subject,
            files,
            more,
        })
    }

    fn commit_file(
        &self,
        root: &std::path::Path,
        hash: &str,
        parent: Option<&str>,
        change: NameStatus,
    ) -> CommitFile {
        let NameStatus { kind, path, from } = change;
        let file = |what, text| CommitFile {
            path: PathBuf::from(&path),
            what,
            text,
        };
        let skipped = |reason: &str| file(What::Skipped(reason.to_owned()), None);
        let text_of = |rev: &str, at: &str| match self.object_text(root, &format!("{rev}:{at}")) {
            Ok(HeadText::Text(text)) => Ok(text),
            Ok(HeadText::NotInHead) => Err("not found in the commit".to_owned()),
            Ok(HeadText::NotText) => Err("not text".to_owned()),
            Ok(HeadText::TooLarge) => Err("too large to compare".to_owned()),
            Err(error) => Err(error.to_string()),
        };
        let text_in = |rev: &str| text_of(rev, &path);
        let old = || match parent {
            Some(parent) => text_in(parent),
            None => Err("no parent".to_owned()),
        };
        match kind {
            Kind::Added => match text_in(hash) {
                Ok(text) => file(
                    What::New {
                        lines: split_lines(&text).len(),
                    },
                    Some(Arc::from(text)),
                ),
                Err(reason) => skipped(&reason),
            },
            Kind::Deleted => match old() {
                Ok(text) => file(
                    What::Deleted {
                        old: split_lines(&text).into_iter().map(str::to_owned).collect(),
                    },
                    None,
                ),
                Err(reason) => skipped(&reason),
            },
            Kind::Modified => match (old(), text_in(hash)) {
                (Ok(old), Ok(new)) => {
                    if split_lines(&new).len() > MAX_DIFF_LINES || new.len() > MAX_DIFF_BYTES {
                        return skipped("too large to compare");
                    }
                    file(
                        What::Blocks {
                            blocks: changed_blocks(&old, &new),
                            lines: split_lines(&new).len(),
                            head: Arc::from(old),
                        },
                        Some(Arc::from(new)),
                    )
                }
                (Err(reason), _) | (_, Err(reason)) => skipped(&reason),
            },
            Kind::Renamed => {
                let from = from.unwrap_or_default();
                let old = match parent {
                    Some(parent) => text_of(parent, &from),
                    None => Err("no parent".to_owned()),
                };
                match (old, text_in(hash)) {
                    (Ok(old), Ok(new)) => {
                        if split_lines(&new).len() > MAX_DIFF_LINES || new.len() > MAX_DIFF_BYTES {
                            return skipped("too large to compare");
                        }
                        file(
                            What::Renamed {
                                from: PathBuf::from(&from),
                                to: PathBuf::from(&path),
                                blocks: changed_blocks(&old, &new),
                                lines: split_lines(&new).len(),
                                head: Arc::from(old),
                            },
                            Some(Arc::from(new)),
                        )
                    }
                    (Err(reason), _) | (_, Err(reason)) => skipped(&reason),
                }
            }
            Kind::Other => skipped("not a plain file"),
        }
    }
}

/// One line of `git diff-tree --name-status -z`.
struct NameStatus {
    kind: Kind,
    /// The path in the commit.
    path: String,
    /// Where a renamed file was.
    from: Option<String>,
}

/// The output of `git diff-tree --name-status -z -M`: a status and a path, and for a rename or
/// a copy the old path and then the new one.
fn parse_name_status(bytes: &[u8]) -> Vec<NameStatus> {
    let text = String::from_utf8_lossy(bytes);
    let mut parts = text.split('\0').filter(|part| !part.is_empty());
    let mut files = Vec::new();
    while let Some(status) = parts.next() {
        let moved = matches!(status.chars().next(), Some('R' | 'C'));
        let Some(first) = parts.next() else {
            break;
        };
        let (from, path) = match moved {
            true => match parts.next() {
                Some(path) => (Some(first), path),
                None => break,
            },
            false => (None, first),
        };
        let kind = match status.chars().next() {
            Some('A') => Kind::Added,
            Some('D') => Kind::Deleted,
            Some('M') => Kind::Modified,
            Some('R') => Kind::Renamed,
            _ => Kind::Other,
        };
        files.push(NameStatus {
            kind,
            path: path.to_owned(),
            from: from.map(str::to_owned),
        });
    }
    files
}

#[cfg(test)]
mod tests;
