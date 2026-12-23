//! User configuration files: where they live and how each is loaded. A file
//! that is missing is normal; one that is unreadable or invalid is reported as
//! a [`ConfigWarning`] and the built-in default is used in its place.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

mod files;
mod keymap;
mod layout;
mod migrate;
mod settings;
mod theme;
mod warning;

pub(crate) use files::{ConfigFile, reset_with_backup};
pub(crate) use keymap::load_keymap;
pub(crate) use layout::load_layout;
pub(crate) use settings::load_settings;
#[cfg(test)]
pub(crate) use theme::load_theme;
pub(crate) use theme::{
    ThemeChoice, installed_theme_path, installed_themes, load_chosen_theme, resolve_theme,
    startup_theme, theme_file_stem, theme_template, theme_templates, themes_dir,
};
pub(crate) use warning::ConfigWarning;

const CONFIG_DIR: &str = "trcode";

/// The directory of the user's files, e.g. `~/.config/trcode`.
pub(crate) fn user_config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join(CONFIG_DIR))
}

/// What was said about the files of the folder from before the rename.
pub(crate) enum MigrationNote {
    /// Something to tell the user.
    Copied(String),
    /// A problem the user should know about.
    Problem(String),
}

/// [`user_config_dir`], once the files of the folder from before the rename (`terminalcode`) are
/// copied into it (they are copied once, never changed or deleted; see `migrate`). Call it once
/// at the start, not where the folder is only looked up.
pub(crate) fn prepare_user_config_dir() -> (Option<PathBuf>, Option<MigrationNote>) {
    let Some(base) = dirs::config_dir() else {
        return (None, None);
    };
    let new = base.join(CONFIG_DIR);
    let old = base.join(migrate::OLD_CONFIG_DIR);
    let note = match migrate::migrate(&old, &new) {
        migrate::Migration::Nothing => None,
        migrate::Migration::Copied { files: 0 } => None,
        migrate::Migration::Copied { files } => Some(MigrationNote::Copied(format!(
            "copied {files} file(s) from {} to {}; the old folder is left as it was",
            old.display(),
            new.display()
        ))),
        migrate::Migration::Incomplete { failed, first, .. } => {
            Some(MigrationNote::Problem(format!(
                "could not copy {failed} file(s) from {} to {} ({first}); trying again at the next start",
                old.display(),
                new.display()
            )))
        }
    };
    (Some(new), note)
}

/// The folder that holds `file`: the new one, or the old one when only that has it (for what
/// is read before the copy is made, such as `--recent`).
pub(crate) fn dir_holding(file: &str) -> Option<PathBuf> {
    let base = dirs::config_dir()?;
    let new = base.join(CONFIG_DIR);
    let old = base.join(migrate::OLD_CONFIG_DIR);
    Some(match !new.join(file).exists() && old.join(file).exists() {
        true => old,
        false => new,
    })
}

/// The text of a user file, or `None` when there is no such file, which is
/// normal. Any other failure to read it is an error.
fn read_user_file(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(source) => Ok(Some(source)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
