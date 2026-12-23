use std::fs;

use crate::buffer::Position;
use crate::components::editor::Editor;
use crate::components::workspace::{SaveHygiene, SaveOutcome, Workspace};
use crate::ui::layout::Axis;

const BOTH: SaveHygiene = SaveHygiene {
    trim_trailing_whitespace: true,
    insert_final_newline: true,
};

/// A workspace showing the file `name` of `dir` with `text`, saved with `hygiene`.
fn showing(dir: &tempfile::TempDir, text: &str, hygiene: SaveHygiene) -> Workspace {
    let path = dir.path().join("a.txt");
    fs::write(&path, text).unwrap();
    let mut workspace = Workspace::new(Editor::default());
    workspace.open_path(&path).unwrap();
    workspace.set_save_hygiene(hygiene);
    workspace
}

fn on_disk(dir: &tempfile::TempDir) -> String {
    fs::read_to_string(dir.path().join("a.txt")).unwrap()
}

fn text(workspace: &Workspace) -> String {
    workspace.active_editor().buffer().text()
}

fn cursors(workspace: &Workspace) -> Vec<(usize, usize)> {
    workspace
        .active_editor()
        .selections()
        .iter()
        .map(|selection| (selection.head().line, selection.head().column))
        .collect()
}

#[test]
fn saving_with_both_on_writes_the_tidied_text_and_the_buffer_matches_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "a  \nb\t\nc", BOTH);
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());

    assert_eq!(workspace.save_active().unwrap(), SaveOutcome::Saved);

    assert_eq!(on_disk(&dir), "xa\nb\nc\n");
    assert_eq!(
        text(&workspace),
        "xa\nb\nc\n",
        "the buffer is what was written"
    );
    assert!(!workspace.active_editor().buffer().is_dirty());
}

#[test]
fn nothing_is_tidied_unless_a_setting_asks_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "a  \nb", SaveHygiene::default());
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());

    workspace.save_active().unwrap();

    assert_eq!(on_disk(&dir), "xa  \nb");
}

#[test]
fn the_tidying_is_one_undo_step_that_brings_the_old_text_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "a  \nb  ", BOTH);
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());
    workspace.save_active().unwrap();
    assert_eq!(text(&workspace), "xa\nb\n");

    workspace.with_editor(|editor| editor.undo().unwrap());

    assert_eq!(
        text(&workspace),
        "xa  \nb  ",
        "one undo undoes the tidying only"
    );
}

#[test]
fn the_cursor_stays_in_its_place_in_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "ab  \ncd  \nef", BOTH);
    workspace.with_editor(|editor| editor.go_to(Position::new(1, 1)));

    workspace.save_active().unwrap();

    assert_eq!(
        cursors(&workspace),
        [(1, 1)],
        "the line above lost its spaces"
    );
}

#[test]
fn a_cursor_in_the_trimmed_spaces_goes_to_the_end_of_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "ab    \ncd", BOTH);
    workspace.with_editor(|editor| editor.go_to(Position::new(0, 4)));

    workspace.save_active().unwrap();

    assert_eq!(cursors(&workspace), [(0, 2)]);
}

#[test]
fn every_cursor_keeps_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "a  \nbcd  \nef", BOTH);
    workspace.with_editor(|editor| {
        editor.go_to(Position::new(0, 0));
        editor.add_cursor(Position::new(1, 2));
        editor.add_cursor(Position::new(2, 1));
    });

    workspace.save_active().unwrap();

    assert_eq!(cursors(&workspace), [(0, 0), (1, 2), (2, 1)]);
    assert_eq!(text(&workspace), "a\nbcd\nef\n");
}

#[test]
fn the_other_pane_of_the_document_keeps_its_cursor_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "a  \nbc", BOTH);
    workspace.with_editor(|editor| editor.go_to(Position::new(1, 1)));
    workspace.split(Axis::Horizontal);
    workspace.with_editor(|editor| editor.go_to(Position::new(0, 0)));

    workspace.save_active().unwrap();

    workspace.focus_next_pane();
    assert_eq!(
        cursors(&workspace),
        [(1, 1)],
        "the first pane kept its cursor"
    );
}

#[test]
fn a_file_that_is_tidy_is_left_alone_and_not_made_dirty() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "a\nb\n", BOTH);
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());
    workspace.with_editor(|editor| editor.undo().unwrap());

    workspace.save_active().unwrap();

    assert_eq!(on_disk(&dir), "a\nb\n");
    assert_eq!(text(&workspace), "a\nb\n");
}

#[test]
fn a_file_with_windows_line_endings_is_ended_with_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "a \r\nb", BOTH);
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());

    workspace.save_active().unwrap();

    assert_eq!(on_disk(&dir), "xa\r\nb\r\n");
}

#[test]
fn a_file_that_is_empty_stays_empty() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = showing(&dir, "", BOTH);
    workspace.with_editor(|editor| editor.insert_text("x").unwrap());
    workspace.with_editor(|editor| editor.undo().unwrap());

    workspace.save_active().unwrap();

    assert_eq!(on_disk(&dir), "");
}
