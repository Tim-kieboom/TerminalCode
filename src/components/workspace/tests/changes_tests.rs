use std::fs;
use std::path::{Path, PathBuf};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tempfile::TempDir;

use crate::app::state::AppState;
use crate::components::editor::{Editor, Motion};
use crate::components::workspace::{ExcerptSource, Workspace, change_items};
use crate::git::changes::{ChangedBlock, ChangedFile, What};
use crate::ui::ComponentKind;
use crate::ui::Render;
use crate::ui::layout::Placement;

const WIDTH: u16 = 50;
const HEIGHT: u16 = 30;

/// `count` lines named `{prefix}0`, `{prefix}1`, ...
fn numbered(prefix: &str, count: usize) -> Vec<String> {
    (0..count).map(|line| format!("{prefix}{line}")).collect()
}

fn text(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn strings(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

/// A block that replaced `old` with the lines `new_range` of the file.
fn block(new: std::ops::Range<usize>, old: &[&str], added: &[&str]) -> ChangedBlock {
    ChangedBlock {
        new,
        old: strings(old),
        added: strings(added),
    }
}

fn changed(path: &Path, blocks: Vec<ChangedBlock>, lines: usize) -> ChangedFile {
    ChangedFile {
        path: path.to_path_buf(),
        what: What::Blocks {
            blocks,
            lines,
            head: std::sync::Arc::from(""),
        },
    }
}

/// A file of `lines` written in a folder.
fn written(dir: &TempDir, name: &str, lines: &[String]) -> PathBuf {
    let path = dir.path().join(name);
    // The last line of a file that ends with a line break is the empty one.
    fs::write(&path, text(lines)).unwrap();
    path
}

fn changes_of(workspace_files: &[ChangedFile]) -> Workspace {
    let mut workspace = Workspace::new(Editor::default());
    let list = change_items(workspace_files);
    workspace
        .open_excerpt(ExcerptSource::Changes, list.items)
        .unwrap();
    workspace
}

fn screen(workspace: &mut Workspace) -> Vec<String> {
    let state = AppState::default();
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal
        .draw(|frame| {
            let placement = Placement::new(ComponentKind::Editor, frame.area());
            workspace.prepare(&placement);
            workspace.render(frame, &state, &placement);
        })
        .unwrap();
    terminal
        .backend()
        .to_string()
        .lines()
        .map(|line| line.trim_matches('"').to_owned())
        .collect()
}

fn press(workspace: &mut Workspace, motion: Motion) {
    if workspace.cross_snippet(motion) {
        return;
    }
    workspace.with_editor(|editor| editor.move_cursor(motion).unwrap());
}

fn line_of_cursor(workspace: &Workspace) -> (String, usize) {
    let editor = workspace.active_editor();
    let name = editor
        .buffer()
        .path()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    (name, editor.selections().primary().head().line)
}

fn text_of(workspace: &Workspace, path: &Path) -> String {
    let document = workspace.document_of_path(path).unwrap();
    workspace.document_info(document).unwrap().2.text()
}

// --- the list ---

#[test]
fn a_changed_line_is_the_lines_around_it_with_the_old_line_above_the_new_one() {
    let file = changed(
        Path::new("a.txt"),
        vec![block(5..6, &["OLD"], &["NEW"])],
        12,
    );

    let items = change_items(&[file]).items;

    assert_eq!(items.len(), 2, "{items:?}");
    // The three lines before, then the new line and the three after, with the old line above.
    assert_eq!((items[0].first_line, items[0].lines), (2, 3));
    assert!(items[0].above.is_empty());
    assert_eq!((items[1].first_line, items[1].lines), (5, 4));
    assert_eq!(items[1].above, strings(&["OLD"]));
    assert_eq!(items[1].note.as_deref(), Some("+1 -1"));
}

#[test]
fn an_added_line_is_one_snippet_with_its_context() {
    let file = changed(Path::new("a.txt"), vec![block(5..6, &[], &["NEW"])], 12);

    let items = change_items(&[file]).items;

    assert_eq!(items.len(), 1);
    assert_eq!((items[0].first_line, items[0].lines), (2, 7));
    assert!(items[0].above.is_empty());
    assert_eq!(items[0].changes[0].offset, 3);
    assert_eq!(items[0].note.as_deref(), Some("+1 -0"));
}

#[test]
fn a_removal_is_drawn_above_the_line_that_now_follows_it() {
    let file = changed(
        Path::new("a.txt"),
        vec![block(5..5, &["gone one", "gone two"], &[])],
        12,
    );

    let items = change_items(&[file]).items;

    assert_eq!(items[1].first_line, 5);
    assert_eq!(items[1].above, strings(&["gone one", "gone two"]));
    assert_eq!(items[1].note.as_deref(), Some("+0 -2"));
}

#[test]
fn changes_that_are_close_share_snippets() {
    let file = changed(
        Path::new("a.txt"),
        vec![block(5..6, &[], &["x"]), block(9..10, &[], &["y"])],
        30,
    );

    let items = change_items(&[file]).items;

    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].changes.len(), 2);
    assert_eq!((items[0].first_line, items[0].lines), (2, 11));
}

#[test]
fn changes_that_are_far_apart_are_separate_snippets() {
    let file = changed(
        Path::new("a.txt"),
        vec![block(5..6, &[], &["x"]), block(40..41, &[], &["y"])],
        60,
    );

    let items = change_items(&[file]).items;

    assert_eq!(items.len(), 2);
    assert_eq!(items[1].first_line, 37);
}

#[test]
fn a_change_at_the_start_of_a_file_has_no_lines_before_it() {
    let file = changed(Path::new("a.txt"), vec![block(0..1, &[], &["x"])], 5);

    let items = change_items(&[file]).items;

    assert_eq!((items[0].first_line, items[0].lines), (0, 4));
}

#[test]
fn a_removal_after_the_last_line_is_drawn_above_it_and_cannot_be_reverted() {
    let file = changed(Path::new("a.txt"), vec![block(3..3, &["tail"], &[])], 3);

    let items = change_items(&[file]).items;

    let last = items.last().unwrap();
    assert_eq!(last.above, strings(&["tail"]));
    assert!(last.changes.is_empty());
}

#[test]
fn a_new_file_is_one_snippet_cut_after_a_few_hundred_lines() {
    let new = |lines| ChangedFile {
        path: PathBuf::from("n.txt"),
        what: What::New { lines },
    };

    let small = change_items(&[new(11)]).items;
    let big = change_items(&[new(1000)]).items;

    assert_eq!((small[0].first_line, small[0].lines), (0, 11));
    assert_eq!(small[0].note.as_deref(), Some("new file, 10 lines"));
    assert_eq!(big[0].lines, 300);
    assert!(big[0].note.as_deref().unwrap().contains("1000"));
}

#[test]
fn a_deleted_file_is_its_old_lines_and_has_no_document() {
    let file = ChangedFile {
        path: PathBuf::from("g.txt"),
        what: What::Deleted {
            old: strings(&["x", "y", ""]),
        },
    };

    let items = change_items(&[file]).items;

    assert!(items[0].deleted);
    assert_eq!(items[0].above, strings(&["x", "y"]));
    assert_eq!(items[0].note.as_deref(), Some("deleted file, 2 lines"));
}

#[test]
fn a_file_that_cannot_be_compared_is_counted_not_listed() {
    let skipped = ChangedFile {
        path: PathBuf::from("b.bin"),
        what: What::Skipped("not text".to_owned()),
    };

    let list = change_items(&[skipped]);

    assert!(list.items.is_empty());
    assert_eq!(list.skipped, 1);
}

// --- the tab ---

#[test]
fn the_old_lines_are_drawn_in_red_above_the_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = numbered("l", 12);
    lines[5] = "NEW".to_owned();
    let path = written(&dir, "a.txt", &lines);
    let mut workspace = changes_of(&[changed(&path, vec![block(5..6, &["OLD"], &["NEW"])], 13)]);

    let rows = screen(&mut workspace);

    let old = rows.iter().position(|row| row.contains(" - OLD")).unwrap();
    let new = rows.iter().position(|row| row.contains("NEW")).unwrap();
    assert!(old < new, "{rows:#?}");
    assert_eq!(new, old + 1, "{rows:#?}");
}

#[test]
fn the_cursor_goes_from_the_context_to_the_new_line_and_never_stops_on_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = numbered("l", 12);
    lines[5] = "NEW".to_owned();
    let path = written(&dir, "a.txt", &lines);
    let mut workspace = changes_of(&[changed(&path, vec![block(5..6, &["OLD"], &["NEW"])], 13)]);
    screen(&mut workspace);

    for _ in 0..3 {
        press(&mut workspace, Motion::Down);
    }

    // l2, l3, l4 are the context: the next line is the new one.
    assert_eq!(line_of_cursor(&workspace), ("a.txt".to_owned(), 5));
    assert_eq!(
        workspace.active_editor().buffer().line_content(5).unwrap(),
        "NEW"
    );
}

#[test]
fn a_deleted_file_is_drawn_and_the_cursor_goes_past_it() {
    let dir = tempfile::tempdir().unwrap();
    let a = written(&dir, "a.txt", &numbered("a", 10));
    let b = written(&dir, "b.txt", &numbered("b", 10));
    let gone = ChangedFile {
        path: dir.path().join("gone.txt"),
        what: What::Deleted {
            old: strings(&["was here", ""]),
        },
    };
    let mut workspace = changes_of(&[
        changed(&a, vec![block(8..9, &[], &["a8"])], 11),
        gone,
        changed(&b, vec![block(1..2, &[], &["b1"])], 11),
    ]);
    let rows = screen(&mut workspace).join("\n");

    assert!(rows.contains(" - was here"), "{rows}");
    assert!(rows.contains("deleted file"), "{rows}");

    // To the last line of a's snippet, then down once more.
    for _ in 0..10 {
        press(&mut workspace, Motion::Down);
        if line_of_cursor(&workspace).0 == "b.txt" {
            break;
        }
    }
    assert_eq!(line_of_cursor(&workspace), ("b.txt".to_owned(), 0));
}

#[test]
fn a_list_that_starts_with_a_deleted_file_puts_the_cursor_in_the_first_file_there_is() {
    let dir = tempfile::tempdir().unwrap();
    let a = written(&dir, "a.txt", &numbered("a", 10));
    let gone = ChangedFile {
        path: dir.path().join("gone.txt"),
        what: What::Deleted {
            old: strings(&["x"]),
        },
    };
    let mut workspace = changes_of(&[gone, changed(&a, vec![block(1..2, &[], &["a1"])], 11)]);
    screen(&mut workspace);

    assert_eq!(line_of_cursor(&workspace).0, "a.txt");
}

#[test]
fn a_list_of_deleted_files_only_cannot_open() {
    let gone = ChangedFile {
        path: PathBuf::from("gone.txt"),
        what: What::Deleted {
            old: strings(&["x"]),
        },
    };
    let mut workspace = Workspace::new(Editor::default());

    let result = workspace.open_excerpt(ExcerptSource::Changes, change_items(&[gone]).items);

    assert!(result.is_err());
}

// --- revert hunk ---

/// A tab of one file whose line 5 is `NEW`, listed as replacing `OLD`; the cursor is on it.
fn replaced_line() -> (Workspace, PathBuf, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = numbered("l", 12);
    lines[5] = "NEW".to_owned();
    let path = written(&dir, "a.txt", &lines);
    let mut workspace = changes_of(&[changed(&path, vec![block(5..6, &["OLD"], &["NEW"])], 13)]);
    screen(&mut workspace);
    for _ in 0..3 {
        press(&mut workspace, Motion::Down);
    }
    (workspace, path, dir)
}

#[test]
fn reverting_a_changed_line_puts_the_old_one_back() {
    let (mut workspace, path, _dir) = replaced_line();

    workspace.revert_hunk().unwrap();

    let now = text_of(&workspace, &path);
    assert_eq!(now.lines().nth(5), Some("OLD"), "{now}");
    assert_eq!(now.lines().count(), 12);
}

#[test]
fn undo_brings_the_reverted_change_back_in_one_step() {
    let (mut workspace, path, _dir) = replaced_line();
    workspace.revert_hunk().unwrap();

    workspace.with_editor(|editor| editor.undo().unwrap());

    assert_eq!(text_of(&workspace, &path).lines().nth(5), Some("NEW"));
}

#[test]
fn reverting_a_removal_puts_the_lines_back_before_the_one_that_follows() {
    let dir = tempfile::tempdir().unwrap();
    let path = written(&dir, "a.txt", &numbered("l", 10));
    let mut workspace = changes_of(&[changed(
        &path,
        vec![block(4..4, &["gone one", "gone two"], &[])],
        11,
    )]);
    screen(&mut workspace);
    // The cursor starts in the first snippet, the context before the removal.
    for _ in 0..3 {
        press(&mut workspace, Motion::Down);
    }
    assert_eq!(line_of_cursor(&workspace).1, 4);

    workspace.revert_hunk().unwrap();

    let now = text_of(&workspace, &path);
    let lines: Vec<&str> = now.lines().collect();
    assert_eq!(&lines[3..7], ["l3", "gone one", "gone two", "l4"], "{now}");
}

#[test]
fn reverting_an_added_line_takes_it_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = numbered("l", 10);
    lines.insert(4, "ADDED".to_owned());
    let path = written(&dir, "a.txt", &lines);
    let mut workspace = changes_of(&[changed(&path, vec![block(4..5, &[], &["ADDED"])], 12)]);
    screen(&mut workspace);
    for _ in 0..4 {
        press(&mut workspace, Motion::Down);
    }

    workspace.revert_hunk().unwrap();

    let now = text_of(&workspace, &path);
    assert!(!now.contains("ADDED"), "{now}");
    assert_eq!(now.lines().count(), 10);
}

#[test]
fn reverting_lines_added_at_the_end_of_a_file_with_no_line_break_takes_the_break_before_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, "one\ntwo\nthree").unwrap();
    let mut workspace = changes_of(&[changed(&path, vec![block(2..3, &[], &["three"])], 3)]);
    screen(&mut workspace);
    for _ in 0..2 {
        press(&mut workspace, Motion::Down);
    }

    workspace.revert_hunk().unwrap();

    assert_eq!(text_of(&workspace, &path), "one\ntwo");
}

#[test]
fn a_line_that_was_edited_since_the_list_was_made_is_not_reverted() {
    let (mut workspace, path, _dir) = replaced_line();
    workspace.with_editor(|editor| editor.insert_text("typed ").unwrap());

    let result = workspace.revert_hunk();

    assert!(result.unwrap_err().contains("refresh"));
    assert!(text_of(&workspace, &path).contains("typed NEW"));
}

#[test]
fn a_snippet_of_context_only_has_nothing_to_revert() {
    let dir = tempfile::tempdir().unwrap();
    let path = written(&dir, "a.txt", &numbered("l", 12));
    let mut workspace = changes_of(&[changed(&path, vec![block(5..6, &["OLD"], &["l5"])], 13)]);
    screen(&mut workspace);

    // The cursor starts in the context before the change.
    let result = workspace.revert_hunk();

    assert!(result.unwrap_err().contains("no change"));
}

#[test]
fn a_tab_that_is_not_a_list_has_nothing_to_revert() {
    let mut workspace = Workspace::new(Editor::default());

    assert!(workspace.revert_hunk().is_err());
}

#[test]
fn an_edited_snippet_says_so_in_its_title() {
    let (mut workspace, _path, _dir) = replaced_line();
    assert!(!screen(&mut workspace).join("\n").contains("[edited"));

    workspace.with_editor(|editor| editor.insert_text("x").unwrap());

    assert!(screen(&mut workspace).join("\n").contains("[edited"));
}

// --- making the list again ---

#[test]
fn the_list_of_a_changes_tab_is_made_again_and_the_tab_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let a = written(&dir, "a.txt", &numbered("a", 10));
    let b = written(&dir, "b.txt", &numbered("b", 10));
    let mut workspace = changes_of(&[changed(&a, vec![block(1..2, &[], &["a1"])], 11)]);
    screen(&mut workspace);

    let items = change_items(&[changed(&b, vec![block(2..3, &[], &["b2"])], 11)]).items;
    let result = workspace.refresh_excerpt_of(ExcerptSource::Changes, items);

    assert_eq!(result, Some(Ok(())));
    let rows = screen(&mut workspace).join("\n");
    assert!(rows.contains("b2") && !rows.contains("a1"), "{rows}");
}

#[test]
fn there_is_no_list_to_make_again_when_no_such_tab_is_open() {
    let mut workspace = Workspace::new(Editor::default());

    let result = workspace.refresh_excerpt_of(ExcerptSource::Changes, Vec::new());

    assert_eq!(result, None);
}

// --- split ---

/// A changed file with the text it had in `HEAD`.
fn changed_from(
    path: &Path,
    blocks: Vec<ChangedBlock>,
    lines: usize,
    head: &[String],
) -> ChangedFile {
    ChangedFile {
        path: path.to_path_buf(),
        what: What::Blocks {
            blocks,
            lines,
            head: std::sync::Arc::from(text(head)),
        },
    }
}

fn split_of(files: &[ChangedFile]) -> Workspace {
    let mut workspace = changes_of(files);
    assert!(workspace.set_excerpt_split(true));
    workspace
}

#[test]
fn split_the_old_line_is_on_the_left_in_the_row_of_the_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let old = numbered("l", 12);
    let mut new = old.clone();
    new[5] = "NEW".to_owned();
    let path = written(&dir, "a.txt", &new);
    let mut old_text = old.clone();
    old_text[5] = "OLD".to_owned();
    let mut workspace = split_of(&[changed_from(
        &path,
        vec![block(5..6, &["OLD"], &["NEW"])],
        13,
        &old_text,
    )]);

    let rows = screen(&mut workspace);

    let row = rows
        .iter()
        .find(|row| row.contains("OLD"))
        .unwrap_or_else(|| panic!("{rows:#?}"));
    assert!(
        row.contains("NEW") && row.find("OLD") < row.find("NEW"),
        "{rows:#?}"
    );
    // The lines that did not change are on both sides.
    let same = rows.iter().find(|row| row.contains("l4")).unwrap();
    assert_eq!(same.matches("l4").count(), 2, "{rows:#?}");
}

#[test]
fn split_removed_lines_have_filler_rows_on_the_right() {
    let dir = tempfile::tempdir().unwrap();
    let new = numbered("l", 10);
    let mut old_text = new.clone();
    old_text.splice(4..4, ["gone one".to_owned(), "gone two".to_owned()]);
    let path = written(&dir, "a.txt", &new);
    let mut workspace = split_of(&[changed_from(
        &path,
        vec![block(4..4, &["gone one", "gone two"], &[])],
        11,
        &old_text,
    )]);

    let rows = screen(&mut workspace);

    let at = rows
        .iter()
        .position(|row| row.contains("gone one"))
        .unwrap();
    assert!(rows[at].find("gone one").unwrap() < 20, "{rows:#?}");
    assert!(rows[at + 1].contains("gone two"), "{rows:#?}");
    // Below them the same line is on both sides, in one row.
    assert_eq!(rows[at + 2].matches("l4").count(), 2, "{rows:#?}");
    // On the right, in the rows of the removed lines, there is nothing.
    assert!(!rows[at][25..].contains("gone"), "{rows:#?}");
}

#[test]
fn split_a_new_file_has_nothing_on_the_left() {
    let dir = tempfile::tempdir().unwrap();
    let path = written(&dir, "n.txt", &strings(&["first", "second"]));
    let file = ChangedFile {
        path,
        what: What::New { lines: 3 },
    };
    let mut workspace = split_of(&[file]);

    let rows = screen(&mut workspace);

    let row = rows.iter().find(|row| row.contains("first")).unwrap();
    assert!(row.find("first").unwrap() > 20, "{rows:#?}");
}

#[test]
fn split_the_cursor_still_crosses_from_the_context_to_the_new_line() {
    let dir = tempfile::tempdir().unwrap();
    let old = numbered("l", 12);
    let mut new = old.clone();
    new[5] = "NEW".to_owned();
    let path = written(&dir, "a.txt", &new);
    let mut workspace = split_of(&[changed_from(
        &path,
        vec![block(5..6, &["l5"], &["NEW"])],
        13,
        &old,
    )]);
    screen(&mut workspace);

    for _ in 0..3 {
        press(&mut workspace, Motion::Down);
    }

    assert_eq!(line_of_cursor(&workspace), ("a.txt".to_owned(), 5));
}

#[test]
fn split_reverting_a_change_works_as_it_does_unsplit() {
    let dir = tempfile::tempdir().unwrap();
    let old = numbered("l", 12);
    let mut new = old.clone();
    new[5] = "NEW".to_owned();
    let path = written(&dir, "a.txt", &new);
    let mut workspace = split_of(&[changed_from(
        &path,
        vec![block(5..6, &["l5"], &["NEW"])],
        13,
        &old,
    )]);
    screen(&mut workspace);
    for _ in 0..3 {
        press(&mut workspace, Motion::Down);
    }

    workspace.revert_hunk().unwrap();

    assert_eq!(text_of(&workspace, &path), text(&old));
}

#[test]
fn split_a_snippet_taller_than_the_pane_scrolls_by_wheel_and_by_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let path = written(&dir, "n.txt", &numbered("n", 100));
    let file = ChangedFile {
        path,
        what: What::New { lines: 101 },
    };
    let mut workspace = split_of(&[file]);
    let rows = screen(&mut workspace);
    assert!(
        rows.iter().any(|row| row.contains("n0")) && !rows.iter().any(|row| row.contains("n50"))
    );

    for _ in 0..20 {
        workspace.scroll_excerpt_at(5, 5, 1);
    }
    let rows = screen(&mut workspace);
    assert!(rows.iter().any(|row| row.contains("n60")), "{rows:#?}");
    assert!(
        rows.iter().any(|row| row.contains("n.txt")),
        "the title stays: {rows:#?}"
    );

    // The cursor leaving the view scrolls to it, and a second frame leaves it there.
    for _ in 0..90 {
        press(&mut workspace, Motion::Down);
    }
    let first = screen(&mut workspace);
    let second = screen(&mut workspace);
    assert!(first.iter().any(|row| row.contains("n90")), "{first:#?}");
    assert_eq!(first, second);
}

#[test]
fn turning_the_split_off_draws_the_old_lines_above_the_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let old = numbered("l", 12);
    let mut new = old.clone();
    new[5] = "NEW".to_owned();
    let path = written(&dir, "a.txt", &new);
    let mut workspace = split_of(&[changed_from(
        &path,
        vec![block(5..6, &["l5"], &["NEW"])],
        13,
        &old,
    )]);
    screen(&mut workspace);

    assert!(workspace.set_excerpt_split(false));

    let rows = screen(&mut workspace);
    let old_row = rows.iter().position(|row| row.contains(" - l5")).unwrap();
    assert!(rows[old_row + 1].contains("NEW"), "{rows:#?}");
}

#[test]
fn a_tab_that_is_not_a_list_cannot_be_split() {
    let mut workspace = Workspace::new(Editor::default());

    assert!(!workspace.set_excerpt_split(true));
    assert_eq!(workspace.excerpt_is_split(), None);
}
