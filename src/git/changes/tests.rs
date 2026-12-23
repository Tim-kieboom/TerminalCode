use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use super::*;

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A repository with `a.txt` (a, b, c, d) and `gone.txt` committed.
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    std::fs::write(dir.path().join("a.txt"), "a\nb\nc\nd\n").unwrap();
    std::fs::write(dir.path().join("gone.txt"), "x\ny\n").unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "first"]);
    dir
}

fn compare_all(dir: &Path, open: &HashMap<PathBuf, String>) -> Vec<ChangedFile> {
    let git = Git::default();
    let status = git.status(dir).unwrap();
    compare(&git, &status.root, &status.entries, open)
}

fn file<'a>(files: &'a [ChangedFile], name: &str) -> &'a ChangedFile {
    files
        .iter()
        .find(|file| file.path.ends_with(name))
        .unwrap_or_else(|| panic!("no {name} in {files:?}"))
}

fn lines_of(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

#[test]
fn a_changed_line_is_a_block_with_the_old_and_the_new_line() {
    let blocks = changed_blocks("a\nb\nc\n", "a\nB\nc\n");

    assert_eq!(
        blocks,
        vec![ChangedBlock {
            new: 1..2,
            old: lines_of(&["b"]),
            added: lines_of(&["B"]),
        }]
    );
}

#[test]
fn an_added_line_has_no_old_lines() {
    let blocks = changed_blocks("a\nc\n", "a\nb\nc\n");

    assert_eq!(blocks[0].new, 1..2);
    assert!(blocks[0].old.is_empty());
    assert_eq!(blocks[0].added, lines_of(&["b"]));
}

#[test]
fn a_removed_line_is_an_empty_range_at_the_line_that_follows() {
    let blocks = changed_blocks("a\nb\nc\n", "a\nc\n");

    assert_eq!(
        blocks,
        vec![ChangedBlock {
            new: 1..1,
            old: lines_of(&["b"]),
            added: Vec::new(),
        }]
    );
}

#[test]
fn a_line_break_of_a_windows_file_is_not_part_of_a_line() {
    let blocks = changed_blocks("a\r\nb\r\n", "a\r\nB\r\n");

    assert_eq!(blocks[0].old, lines_of(&["b"]));
    assert_eq!(blocks[0].added, lines_of(&["B"]));
}

#[test]
fn texts_that_are_the_same_have_no_blocks() {
    assert!(changed_blocks("a\nb\n", "a\nb\n").is_empty());
}

#[test]
fn a_file_changed_in_the_working_tree_is_compared_with_head() {
    let dir = repository();
    std::fs::write(dir.path().join("a.txt"), "a\nB\nc\nd\n").unwrap();

    let files = compare_all(dir.path(), &HashMap::new());

    let What::Blocks { blocks, lines, .. } = &file(&files, "a.txt").what else {
        panic!("{files:?}");
    };
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].added, self::lines_of(&["B"]));
    assert_eq!(*lines, 5);
}

#[test]
fn a_staged_change_is_compared_the_same_way() {
    let dir = repository();
    std::fs::write(dir.path().join("a.txt"), "a\nb\nc\nd\ne\n").unwrap();
    git(dir.path(), &["add", "a.txt"]);

    let files = compare_all(dir.path(), &HashMap::new());

    let What::Blocks { blocks, .. } = &file(&files, "a.txt").what else {
        panic!("{files:?}");
    };
    assert_eq!(blocks[0].added, lines_of(&["e"]));
}

#[test]
fn the_text_of_an_open_file_is_used_in_place_of_the_disk() {
    let dir = repository();
    std::fs::write(dir.path().join("a.txt"), "a\nB\nc\nd\n").unwrap();
    let status = Git::default().status(dir.path()).unwrap();
    let path = status.root.join("a.txt");
    let open = HashMap::from([(path, "a\nb\nc\nTYPED\n".to_owned())]);

    let files = compare(&Git::default(), &status.root, &status.entries, &open);

    let What::Blocks { blocks, .. } = &file(&files, "a.txt").what else {
        panic!("{files:?}");
    };
    assert_eq!(blocks[0].added, lines_of(&["TYPED"]));
}

#[test]
fn an_untracked_file_is_all_new() {
    let dir = repository();
    std::fs::write(dir.path().join("new.txt"), "1\n2\n").unwrap();

    let files = compare_all(dir.path(), &HashMap::new());

    assert_eq!(file(&files, "new.txt").what, What::New { lines: 3 });
}

#[test]
fn the_files_of_an_untracked_folder_are_each_listed() {
    let dir = repository();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/one.txt"), "1\n").unwrap();
    std::fs::write(dir.path().join("sub/two.txt"), "2\n").unwrap();

    let files = compare_all(dir.path(), &HashMap::new());

    assert!(matches!(file(&files, "one.txt").what, What::New { .. }));
    assert!(matches!(file(&files, "two.txt").what, What::New { .. }));
}

#[test]
fn a_deleted_file_has_the_lines_it_had() {
    let dir = repository();
    std::fs::remove_file(dir.path().join("gone.txt")).unwrap();

    let files = compare_all(dir.path(), &HashMap::new());

    assert_eq!(
        file(&files, "gone.txt").what,
        What::Deleted {
            old: lines_of(&["x", "y", ""])
        }
    );
}

#[test]
fn a_rename_alone_is_one_renamed_file_with_nothing_changed_and_no_deleted_one() {
    let dir = repository();
    git(dir.path(), &["mv", "gone.txt", "moved.txt"]);

    let files = compare_all(dir.path(), &HashMap::new());

    let What::Renamed {
        from, to, blocks, ..
    } = &file(&files, "moved.txt").what
    else {
        panic!("{files:?}");
    };
    assert_eq!(from, Path::new("gone.txt"));
    assert_eq!(to, Path::new("moved.txt"));
    assert!(blocks.is_empty());
    assert!(
        !files.iter().any(|file| file.path.ends_with("gone.txt")),
        "the old name is not a file of its own: {files:?}"
    );
}

#[test]
fn a_renamed_file_that_was_edited_shows_only_what_the_edit_changed() {
    let dir = repository();
    git(dir.path(), &["mv", "a.txt", "b.txt"]);
    std::fs::write(dir.path().join("b.txt"), "a\nb\nC\nd\n").unwrap();

    let files = compare_all(dir.path(), &HashMap::new());

    let What::Renamed { blocks, lines, .. } = &file(&files, "b.txt").what else {
        panic!("{files:?}");
    };
    assert_eq!(blocks.len(), 1, "not every line is new: {blocks:?}");
    assert_eq!(blocks[0].old, lines_of(&["c"]));
    assert_eq!(blocks[0].added, lines_of(&["C"]));
    assert_eq!(*lines, 5);
}

#[test]
fn text_not_saved_yet_in_a_renamed_file_is_compared_with_the_old_file() {
    let dir = repository();
    git(dir.path(), &["mv", "a.txt", "b.txt"]);
    let status = Git::default().status(dir.path()).unwrap();
    let open = HashMap::from([(status.root.join("b.txt"), "a\nb\nc\nTYPED\n".to_owned())]);

    let files = compare(&Git::default(), &status.root, &status.entries, &open);

    let What::Renamed { blocks, .. } = &file(&files, "b.txt").what else {
        panic!("{files:?}");
    };
    assert_eq!(blocks[0].added, lines_of(&["TYPED"]));
}

#[test]
fn a_renamed_file_that_is_gone_from_the_disk_is_the_old_one_deleted() {
    let dir = repository();
    git(dir.path(), &["mv", "gone.txt", "moved.txt"]);
    std::fs::remove_file(dir.path().join("moved.txt")).unwrap();

    let files = compare_all(dir.path(), &HashMap::new());

    assert!(matches!(
        file(&files, "gone.txt").what,
        What::Deleted { .. }
    ));
    assert!(!files.iter().any(|f| matches!(f.what, What::Renamed { .. })));
}

#[test]
fn a_binary_file_is_skipped_with_a_reason() {
    let dir = repository();
    std::fs::write(dir.path().join("a.txt"), b"a\0b").unwrap();

    let files = compare_all(dir.path(), &HashMap::new());

    assert_eq!(
        file(&files, "a.txt").what,
        What::Skipped("not text".to_owned())
    );
}

#[test]
fn an_open_file_with_unsaved_changes_is_listed_though_git_does_not_list_it() {
    let dir = repository();
    let status = Git::default().status(dir.path()).unwrap();
    assert!(status.entries.is_empty());
    let path = status.root.join("a.txt");
    let open = HashMap::from([(path, "a\nb\nTYPED\nd\n".to_owned())]);

    let files = compare(&Git::default(), &status.root, &status.entries, &open);

    let What::Blocks { blocks, .. } = &file(&files, "a.txt").what else {
        panic!("{files:?}");
    };
    assert_eq!(blocks[0].added, lines_of(&["TYPED"]));
}

#[test]
fn an_open_file_as_it_is_in_head_is_not_listed() {
    let dir = repository();
    let status = Git::default().status(dir.path()).unwrap();
    let open = HashMap::from([(status.root.join("a.txt"), "a\nb\nc\nd\n".to_owned())]);

    let files = compare(&Git::default(), &status.root, &status.entries, &open);

    assert!(files.is_empty(), "{files:?}");
}

#[test]
fn an_open_file_that_head_does_not_have_is_not_listed_by_its_unsaved_changes() {
    let dir = repository();
    let status = Git::default().status(dir.path()).unwrap();
    let open = HashMap::from([(status.root.join("scratch.txt"), "x\n".to_owned())]);

    let files = compare(&Git::default(), &status.root, &status.entries, &open);

    assert!(files.is_empty(), "{files:?}");
}
