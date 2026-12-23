//! The move from the config folder `terminalcode` to `trcode` (`docs/design.md`, "Names for
//! 1.0"). The files of the old folder are **copied** once, never moved, changed or deleted, so a
//! version from before the rename still finds its files; from then on the new folder is the only
//! one that is read and written.

use std::fs;
use std::io;
use std::path::Path;

/// The folder of the versions before the rename, beside the new one.
pub(super) const OLD_CONFIG_DIR: &str = "terminalcode";

/// Made in the new folder when everything of the old one is there: the copy is not made again.
const DONE: &str = ".copied-from-terminalcode";

/// What [`migrate`] did.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Migration {
    /// No old folder, or it was copied before.
    Nothing,
    /// The files that were not in the new folder are now.
    Copied { files: usize },
    /// Some files could not be copied; the next start tries again (what is copied is kept).
    Incomplete {
        files: usize,
        failed: usize,
        first: String,
    },
}

/// What a walk over the old folder did so far.
#[derive(Default)]
struct Run {
    copied: usize,
    failed: usize,
    first: Option<String>,
}

impl Run {
    fn fail(&mut self, path: &Path, error: &io::Error) {
        self.failed += 1;
        self.first
            .get_or_insert_with(|| format!("{}: {error}", path.display()));
    }
}

/// Copies every file of `old` that `new` does not have yet, in the folders below too. A file of
/// the new folder is never touched, so a second run (after a failure) adds what is missing and
/// nothing else; links are left out.
pub(super) fn migrate(old: &Path, new: &Path) -> Migration {
    if !old.is_dir() || new.join(DONE).exists() {
        return Migration::Nothing;
    }
    let mut run = Run::default();
    copy_folder(old, new, &mut run);
    if run.failed == 0
        && let Err(error) = fs::write(new.join(DONE), "")
    {
        run.fail(&new.join(DONE), &error);
    }
    match run.first {
        None => Migration::Copied { files: run.copied },
        Some(first) => Migration::Incomplete {
            files: run.copied,
            failed: run.failed,
            first,
        },
    }
}

fn copy_folder(old: &Path, new: &Path, run: &mut Run) {
    if let Err(error) = fs::create_dir_all(new) {
        return run.fail(new, &error);
    }
    let entries = match fs::read_dir(old) {
        Ok(entries) => entries,
        Err(error) => return run.fail(old, &error),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                run.fail(old, &error);
                continue;
            }
        };
        let (from, to) = (entry.path(), new.join(entry.file_name()));
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => copy_folder(&from, &to, run),
            Ok(kind) if kind.is_file() => copy_file(&from, &to, run),
            Ok(_) => {}
            Err(error) => run.fail(&from, &error),
        }
    }
}

/// Copies one file unless the new folder has it. It is written beside its place and renamed, so
/// a copy that stops halfway is not taken for the file the next time.
fn copy_file(from: &Path, to: &Path, run: &mut Run) {
    if to.symlink_metadata().is_ok() {
        return;
    }
    let mut temporary = to.as_os_str().to_owned();
    temporary.push(".copying");
    let temporary = Path::new(&temporary);
    let result = fs::copy(from, temporary).and_then(|_| fs::rename(temporary, to));
    match result {
        Ok(()) => run.copied += 1,
        Err(error) => {
            let _ = fs::remove_file(temporary);
            run.fail(from, &error);
        }
    }
}

#[cfg(test)]
mod tests;
