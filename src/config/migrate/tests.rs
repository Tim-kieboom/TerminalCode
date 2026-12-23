use std::fs;
use std::path::Path;

use super::*;

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

fn folders() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let base = tempfile::tempdir().unwrap();
    let (old, new) = (base.path().join("terminalcode"), base.path().join("trcode"));
    (base, old, new)
}

#[test]
fn nothing_is_done_without_an_old_folder() {
    let (_base, old, new) = folders();

    assert_eq!(migrate(&old, &new), Migration::Nothing);
    assert!(!new.exists(), "no new folder is made for nothing");
}

#[test]
fn every_file_is_copied_folders_below_too_and_the_old_ones_stay() {
    let (_base, old, new) = folders();
    write(&old, "settings.jsonc", "{}");
    write(&old, "keymap.toml", "keys");
    write(&old, "themes/mine.toml", "theme");
    write(&old, "plugins/git/git.wasm", "wasm");

    assert_eq!(migrate(&old, &new), Migration::Copied { files: 4 });

    assert_eq!(read(&new, "settings.jsonc"), "{}");
    assert_eq!(read(&new, "themes/mine.toml"), "theme");
    assert_eq!(read(&new, "plugins/git/git.wasm"), "wasm");
    assert_eq!(
        read(&old, "keymap.toml"),
        "keys",
        "the old folder is as it was"
    );
    assert!(!old.join(DONE).exists());
}

#[test]
fn a_file_the_new_folder_has_is_never_overwritten() {
    let (_base, old, new) = folders();
    write(&old, "settings.jsonc", "old");
    write(&old, "keymap.toml", "old keys");
    write(&new, "settings.jsonc", "new");

    assert_eq!(migrate(&old, &new), Migration::Copied { files: 1 });

    assert_eq!(read(&new, "settings.jsonc"), "new");
    assert_eq!(read(&new, "keymap.toml"), "old keys");
}

#[test]
fn it_is_done_once_and_what_the_old_folder_gets_later_is_not_copied() {
    let (_base, old, new) = folders();
    write(&old, "settings.jsonc", "{}");
    migrate(&old, &new);
    write(&old, "late.toml", "written by an older version");
    fs::remove_file(new.join("settings.jsonc")).unwrap();

    assert_eq!(migrate(&old, &new), Migration::Nothing);

    assert!(!new.join("late.toml").exists());
    assert!(
        !new.join("settings.jsonc").exists(),
        "not made again either"
    );
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_reported_and_the_next_run_adds_it() {
    use std::os::unix::fs::PermissionsExt;
    let (_base, old, new) = folders();
    write(&old, "settings.jsonc", "{}");
    write(&old, "locked.toml", "secret");
    let locked = old.join("locked.toml");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&locked).is_ok() {
        // Running as a user the mode does not bind (root): nothing to test.
        return;
    }

    let outcome = migrate(&old, &new);

    let Migration::Incomplete {
        files,
        failed,
        first,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!((files, failed), (1, 1));
    assert!(first.contains("locked.toml"), "{first}");
    assert!(!new.join(DONE).exists(), "not marked as done");
    assert!(
        !new.join("locked.toml.copying").exists(),
        "no half file is left"
    );
    assert_eq!(read(&new, "settings.jsonc"), "{}");

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(migrate(&old, &new), Migration::Copied { files: 1 });
    assert_eq!(read(&new, "locked.toml"), "secret");
}

#[cfg(unix)]
#[test]
fn links_are_left_out() {
    let (_base, old, new) = folders();
    write(&old, "real.toml", "x");
    std::os::unix::fs::symlink(old.join("real.toml"), old.join("link.toml")).unwrap();

    assert_eq!(migrate(&old, &new), Migration::Copied { files: 1 });
    assert!(!new.join("link.toml").exists());
}

#[test]
fn a_new_folder_that_is_a_file_is_reported() {
    let (_base, old, new) = folders();
    write(&old, "settings.jsonc", "{}");
    fs::write(&new, "in the way").unwrap();

    let outcome = migrate(&old, &new);

    assert!(
        matches!(outcome, Migration::Incomplete { failed: 1, .. }),
        "{outcome:?}"
    );
}
