use std::path::Path;
use std::process::Command;

use super::*;

fn git(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A repository with `a.txt` (a, b, c, d) and `gone.txt` committed as "first".
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(dir.path().join("a.txt"), "a\nb\nc\nd\n").unwrap();
    std::fs::write(dir.path().join("gone.txt"), "x\ny\n").unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "first"]);
    dir
}

fn commit_all(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

fn diff(dir: &Path, rev: &str) -> Result<CommitDiff, GitError> {
    let root = std::fs::canonicalize(dir).unwrap();
    Git::default().commit_diff(&root, rev)
}

fn file<'a>(diff: &'a CommitDiff, name: &str) -> &'a CommitFile {
    diff.files
        .iter()
        .find(|file| file.path == Path::new(name))
        .unwrap_or_else(|| panic!("no {name} in {:?}", diff.files))
}

#[test]
fn a_commit_is_what_it_changed_against_its_parent() {
    let dir = repository();
    std::fs::write(dir.path().join("a.txt"), "a\nB\nc\nd\n").unwrap();
    std::fs::write(dir.path().join("new.txt"), "n1\nn2\n").unwrap();
    std::fs::remove_file(dir.path().join("gone.txt")).unwrap();
    commit_all(dir.path(), "second");
    // Later changes to the working tree play no part.
    std::fs::write(dir.path().join("a.txt"), "later\n").unwrap();

    let diff = diff(dir.path(), "HEAD").unwrap();

    assert_eq!(diff.subject, "second");
    assert_eq!(diff.hash, git(dir.path(), &["rev-parse", "HEAD"]));
    assert_eq!(diff.short(), &diff.hash[..7]);
    assert_eq!(diff.more, 0);
    assert_eq!(diff.files.len(), 3);
    let a = file(&diff, "a.txt");
    assert_eq!(a.text.as_deref(), Some("a\nB\nc\nd\n"));
    match &a.what {
        What::Blocks { blocks, head, .. } => {
            assert_eq!(blocks.len(), 1);
            assert_eq!(
                (blocks[0].old.clone(), blocks[0].added.clone()),
                (vec!["b".to_owned()], vec!["B".to_owned()])
            );
            assert_eq!(&**head, "a\nb\nc\nd\n");
        }
        other => panic!("{other:?}"),
    }
    let new = file(&diff, "new.txt");
    assert_eq!(new.what, What::New { lines: 3 });
    assert_eq!(new.text.as_deref(), Some("n1\nn2\n"));
    let gone = file(&diff, "gone.txt");
    assert_eq!(
        gone.what,
        What::Deleted {
            old: vec!["x".to_owned(), "y".to_owned(), String::new()]
        }
    );
    assert_eq!(gone.text, None);
}

#[test]
fn a_renamed_file_is_one_renamed_file_in_the_commit_with_no_deleted_or_new_one() {
    let dir = repository();
    git(dir.path(), &["mv", "gone.txt", "moved.txt"]);
    git(dir.path(), &["mv", "a.txt", "b.txt"]);
    std::fs::write(dir.path().join("b.txt"), "a\nb\nC\nd\n").unwrap();
    commit_all(dir.path(), "moves");

    let diff = diff(dir.path(), "HEAD").unwrap();

    assert_eq!(diff.files.len(), 2, "{:?}", diff.files);
    let moved = file(&diff, "moved.txt");
    let What::Renamed {
        from, to, blocks, ..
    } = &moved.what
    else {
        panic!("{:?}", moved.what);
    };
    assert_eq!(
        (from.as_path(), to.as_path()),
        (Path::new("gone.txt"), Path::new("moved.txt"))
    );
    assert!(blocks.is_empty());
    assert_eq!(moved.text.as_deref(), Some("x\ny\n"));
    let edited = file(&diff, "b.txt");
    let What::Renamed { from, blocks, .. } = &edited.what else {
        panic!("{:?}", edited.what);
    };
    assert_eq!(from, Path::new("a.txt"));
    assert_eq!(blocks.len(), 1, "only the edited line differs: {blocks:?}");
    assert_eq!(blocks[0].added, vec!["C".to_owned()]);
}

#[test]
fn an_older_commit_is_found_by_its_hash_or_a_name() {
    let dir = repository();
    let first = git(dir.path(), &["rev-parse", "HEAD"]);
    std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
    commit_all(dir.path(), "second");

    let by_hash = diff(dir.path(), &first[..10]).unwrap();
    let by_name = diff(dir.path(), "HEAD~1").unwrap();

    assert_eq!(by_hash, by_name);
    assert_eq!(by_hash.subject, "first");
}

#[test]
fn the_first_commit_is_compared_with_nothing_so_every_file_is_new() {
    let dir = repository();

    let diff = diff(dir.path(), "HEAD").unwrap();

    assert_eq!(diff.files.len(), 2);
    assert!(
        diff.files
            .iter()
            .all(|file| matches!(file.what, What::New { .. }))
    );
    assert_eq!(file(&diff, "a.txt").text.as_deref(), Some("a\nb\nc\nd\n"));
}

#[test]
fn a_merge_is_shown_against_its_first_parent() {
    let dir = repository();
    git(dir.path(), &["checkout", "-q", "-b", "feature"]);
    std::fs::write(dir.path().join("feature.txt"), "f\n").unwrap();
    commit_all(dir.path(), "on the branch");
    git(dir.path(), &["checkout", "-q", "main"]);
    std::fs::write(dir.path().join("main.txt"), "m\n").unwrap();
    commit_all(dir.path(), "on main");
    git(
        dir.path(),
        &["merge", "-q", "--no-ff", "-m", "merge", "feature"],
    );

    let diff = diff(dir.path(), "HEAD").unwrap();

    // What the merge brought into main: the branch's file, not main's own.
    assert_eq!(diff.subject, "merge");
    let names: Vec<_> = diff.files.iter().map(|file| file.path.clone()).collect();
    assert_eq!(names, vec![PathBuf::from("feature.txt")]);
}

#[test]
fn a_commit_of_more_files_than_the_cap_shows_the_first_ones_and_counts_the_rest() {
    let dir = repository();
    for number in 0..(MAX_FILES + 5) {
        std::fs::write(dir.path().join(format!("f{number:03}.txt")), "x\n").unwrap();
    }
    commit_all(dir.path(), "many");

    let diff = diff(dir.path(), "HEAD").unwrap();

    assert_eq!(diff.files.len(), MAX_FILES);
    assert_eq!(diff.more, 5);
    assert_eq!(diff.files[0].path, PathBuf::from("f000.txt"));
}

#[test]
fn a_file_that_is_not_text_is_skipped_with_the_reason() {
    let dir = repository();
    std::fs::write(dir.path().join("image.bin"), [0u8, 1, 2, 0, 255]).unwrap();
    commit_all(dir.path(), "binary");

    let diff = diff(dir.path(), "HEAD").unwrap();

    assert_eq!(
        file(&diff, "image.bin").what,
        What::Skipped("not text".to_owned())
    );
}

#[test]
fn something_that_is_not_a_commit_is_refused() {
    let dir = repository();

    for rev in [
        "",
        "  ",
        "nothing-like-it",
        "--all",
        "-h",
        "a b",
        "HE\nAD",
        "HEAD\u{7}",
    ] {
        let error = diff(dir.path(), rev).unwrap_err();
        assert!(
            error.to_string().contains("is not a commit"),
            "{rev:?}: {error}"
        );
    }
}

fn log(dir: &Path, offset: usize, limit: usize) -> (Vec<LogEntry>, bool) {
    let root = std::fs::canonicalize(dir).unwrap();
    Git::default().log(&root, offset, limit).unwrap()
}

#[test]
fn the_log_is_newest_first_with_who_and_when() {
    let dir = repository();
    std::fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
    commit_all(dir.path(), "second | with a bar and: a colon");

    let (entries, more) = log(dir.path(), 0, 10);

    assert!(!more);
    let subjects: Vec<_> = entries.iter().map(|entry| entry.subject.as_str()).collect();
    assert_eq!(subjects, ["second | with a bar and: a colon", "first"]);
    assert_eq!(entries[0].hash, git(dir.path(), &["rev-parse", "HEAD"]));
    assert_eq!(entries[0].author, "Test");
    // The day: 2026-12-21.
    assert_eq!(entries[0].date.len(), 10, "{:?}", entries[0].date);
    assert_eq!(entries[0].date.matches('-').count(), 2);
}

#[test]
fn the_log_comes_in_pages_and_says_when_there_is_more() {
    let dir = repository();
    for number in 0..4 {
        std::fs::write(dir.path().join("a.txt"), format!("{number}\n")).unwrap();
        commit_all(dir.path(), &format!("c{number}"));
    }

    let (first, more) = log(dir.path(), 0, 2);
    let (second, more_after) = log(dir.path(), 2, 2);
    let (last, none_left) = log(dir.path(), 4, 2);

    let subjects = |entries: &[LogEntry]| -> Vec<String> {
        entries.iter().map(|entry| entry.subject.clone()).collect()
    };
    assert_eq!(
        (subjects(&first), more),
        (vec!["c3".into(), "c2".into()], true)
    );
    assert_eq!(
        (subjects(&second), more_after),
        (vec!["c1".into(), "c0".into()], true)
    );
    assert_eq!((subjects(&last), none_left), (vec!["first".into()], false));
}

#[test]
fn a_repository_with_no_commit_has_an_empty_log() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);

    assert_eq!(log(dir.path(), 0, 10), (Vec::new(), false));
}
