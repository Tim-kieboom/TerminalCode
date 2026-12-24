use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tempfile::TempDir;

use crate::app::state::AppState;
use crate::components::editor::{Editor, Motion};
use crate::components::workspace::{CloseResult, ExcerptItem, ExcerptSource, Workspace};
use crate::event::mouse::Clicks;
use crate::ui::ComponentKind;
use crate::ui::Render;
use crate::ui::layout::Placement;

const WIDTH: u16 = 50;
const HEIGHT: u16 = 24;

/// A folder with `a.txt` (lines `a0` to `a9`), `b.txt` (`b0` to `b9`) and `c.txt` (`c0` to `c9`).
fn folder() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        let text: String = (0..10).map(|line| format!("{name}{line}\n")).collect();
        fs::write(dir.path().join(format!("{name}.txt")), text).unwrap();
    }
    dir
}

fn item(dir: &TempDir, name: &str, first_line: usize, lines: usize) -> ExcerptItem {
    ExcerptItem {
        path: dir.path().join(name),
        first_line,
        lines,
        note: None,
        ..ExcerptItem::default()
    }
}

/// A workspace with an excerpt tab of `items`.
fn excerpt_of(items: Vec<ExcerptItem>) -> Workspace {
    let mut workspace = Workspace::new(Editor::default());
    workspace.open_excerpt(ExcerptSource::Demo, items).unwrap();
    workspace
}

fn draw(workspace: &mut Workspace, height: u16) -> Vec<String> {
    let state = AppState::default();
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, height)).unwrap();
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

fn screen(workspace: &mut Workspace) -> Vec<String> {
    draw(workspace, HEIGHT)
}

fn row_of(rows: &[String], text: &str) -> Option<usize> {
    rows.iter().position(|row| row.contains(text))
}

/// A cursor key, as the app handles it.
fn press(workspace: &mut Workspace, motion: Motion) {
    if workspace.cross_snippet(motion) {
        return;
    }
    workspace.with_editor(|editor| editor.move_cursor(motion).unwrap());
}

fn type_in_cursor(workspace: &mut Workspace, text: &str) {
    workspace.with_editor(|editor| editor.insert_text(text).unwrap());
}

fn undo(workspace: &mut Workspace) {
    workspace.with_editor(|editor| editor.undo().unwrap());
}

fn text_of(workspace: &Workspace, path: &Path) -> String {
    let document = workspace.document_of_path(path).unwrap();
    workspace.document_info(document).unwrap().2.text()
}

/// The file and the line the cursor is on.
fn cursor_in(workspace: &Workspace) -> (String, usize) {
    let editor = workspace.active_editor();
    let name = editor
        .buffer()
        .path()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    (name, editor.selections().primary().head().line)
}

#[test]
fn a_tab_shows_the_ranges_of_several_documents() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 2, 3), item(&dir, "b.txt", 0, 2)]);

    let rows = screen(&mut workspace).join("\n");

    for shown in ["a2", "a3", "a4", "b0", "b1"] {
        assert!(rows.contains(shown), "{shown} is missing:\n{rows}");
    }
    for hidden in ["a1", "a5", "b2"] {
        assert!(!rows.contains(hidden), "{hidden} is shown:\n{rows}");
    }
}

#[test]
fn down_at_the_end_of_a_snippet_goes_to_the_first_line_of_the_next_one() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 2, 2), item(&dir, "b.txt", 5, 2)]);
    screen(&mut workspace);

    assert_eq!(cursor_in(&workspace), ("a.txt".to_owned(), 2));
    press(&mut workspace, Motion::Down);
    assert_eq!(cursor_in(&workspace), ("a.txt".to_owned(), 3));
    press(&mut workspace, Motion::Down);

    assert_eq!(cursor_in(&workspace), ("b.txt".to_owned(), 5));
}

#[test]
fn up_at_the_start_of_a_snippet_goes_to_the_last_line_of_the_one_before() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 2, 2), item(&dir, "b.txt", 5, 2)]);
    screen(&mut workspace);
    press(&mut workspace, Motion::Down);
    press(&mut workspace, Motion::Down);

    press(&mut workspace, Motion::Up);

    assert_eq!(cursor_in(&workspace), ("a.txt".to_owned(), 3));
}

#[test]
fn the_cursor_does_not_leave_the_last_snippet_downwards() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2)]);
    screen(&mut workspace);

    press(&mut workspace, Motion::Down);
    press(&mut workspace, Motion::Down);
    press(&mut workspace, Motion::Down);

    assert_eq!(cursor_in(&workspace), ("a.txt".to_owned(), 1));
}

#[test]
fn a_jump_out_of_a_snippet_stops_at_its_edge() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 2, 3), item(&dir, "b.txt", 0, 2)]);
    screen(&mut workspace);

    press(&mut workspace, Motion::DocumentEnd);

    assert_eq!(cursor_in(&workspace).0, "a.txt");
    assert_eq!(cursor_in(&workspace).1, 4);
}

#[test]
fn edits_go_into_the_documents_and_undo_acts_on_the_document_the_cursor_is_in() {
    let dir = folder();
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 1), item(&dir, "b.txt", 0, 1)]);
    screen(&mut workspace);

    type_in_cursor(&mut workspace, "X");
    press(&mut workspace, Motion::Down);
    type_in_cursor(&mut workspace, "Y");
    assert!(text_of(&workspace, &a).starts_with("Xa0"));
    assert!(text_of(&workspace, &b).starts_with("Yb0"));

    undo(&mut workspace);
    assert!(text_of(&workspace, &b).starts_with("b0"), "b is undone");
    assert!(text_of(&workspace, &a).starts_with("Xa0"), "a is left");

    press(&mut workspace, Motion::Up);
    undo(&mut workspace);
    assert!(text_of(&workspace, &a).starts_with("a0"), "a is undone");
}

#[test]
fn a_snippet_grows_with_its_lines_and_the_ones_below_move() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 2)]);
    let before = row_of(&screen(&mut workspace), "b0").unwrap();

    press(&mut workspace, Motion::LineEnd);
    workspace.with_editor(|editor| editor.insert_newline().unwrap());
    type_in_cursor(&mut workspace, "new");
    let rows = screen(&mut workspace);

    assert!(row_of(&rows, "new").is_some(), "{rows:?}");
    assert_eq!(row_of(&rows, "b0"), Some(before + 1), "{rows:?}");
}

#[test]
fn a_snippet_shrinks_when_its_lines_are_deleted() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 2)]);
    let before = row_of(&screen(&mut workspace), "b0").unwrap();

    workspace.with_editor(|editor| {
        editor.select(Motion::Down).unwrap();
        editor.select(Motion::Down).unwrap();
        editor.delete_backward().unwrap();
    });
    let rows = screen(&mut workspace);

    assert!(row_of(&rows, "b0").unwrap() < before, "{rows:?}");
}

#[test]
fn a_file_is_read_when_its_snippet_comes_into_view() {
    let dir = folder();
    let items = vec![item(&dir, "a.txt", 0, 10), item(&dir, "b.txt", 0, 2)];
    let mut workspace = excerpt_of(items);
    let documents = workspace.document_count();

    // Room for the first snippet only.
    let rows = draw(&mut workspace, 12);
    assert_eq!(row_of(&rows, "b0"), None, "{rows:?}");
    assert_eq!(workspace.document_count(), documents, "b is not read yet");

    screen(&mut workspace);
    assert_eq!(workspace.document_count(), documents + 1, "b is read now");
}

#[test]
fn the_same_file_in_a_normal_tab_and_in_the_excerpt_tab_is_one_document() {
    let dir = folder();
    let a = dir.path().join("a.txt");
    let mut workspace = Workspace::new(Editor::default());
    workspace.open_path(&a).unwrap();
    let documents = workspace.document_count();
    workspace
        .open_excerpt(
            ExcerptSource::Demo,
            vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 2)],
        )
        .unwrap();
    assert_eq!(
        workspace.document_count(),
        documents,
        "a is shared, b not read yet"
    );

    // Back to the normal tab: type in it.
    workspace.previous_tab();
    type_in_cursor(&mut workspace, "Z");
    workspace.next_tab();
    let rows = screen(&mut workspace).join("\n");

    assert!(rows.contains("Za0"), "{rows}");
    assert_eq!(
        workspace.document_count(),
        documents + 1,
        "b is read, a is shared"
    );
}

#[test]
fn a_very_long_line_is_clipped_in_its_snippet_and_not_wrapped() {
    let dir = folder();
    fs::write(
        dir.path().join("a.txt"),
        format!("{}\nsecond\n", "x".repeat(400)),
    )
    .unwrap();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 1)]);
    workspace.set_wrap(true);

    let rows = screen(&mut workspace);

    assert_eq!(
        row_of(&rows, "second").unwrap() + 2,
        row_of(&rows, "b0").unwrap(),
        "a snippet of two lines is two rows tall: {rows:?}"
    );
}

#[test]
fn closing_the_tab_asks_when_a_snippet_that_is_not_active_has_unsaved_changes() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 1), item(&dir, "b.txt", 0, 1)]);
    screen(&mut workspace);
    press(&mut workspace, Motion::Down);
    type_in_cursor(&mut workspace, "Y");
    press(&mut workspace, Motion::Up);

    let first = workspace.close_tab();
    let second = workspace.close_tab();

    assert!(matches!(first, CloseResult::Unsaved(_)), "{first:?}");
    assert_eq!(second, CloseResult::Closed);
}

#[test]
fn closing_the_tab_closes_the_documents_nothing_else_shows() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 1), item(&dir, "b.txt", 0, 1)]);
    screen(&mut workspace);
    let with_excerpt = workspace.document_count();

    assert_eq!(workspace.close_tab(), CloseResult::Closed);

    assert_eq!(workspace.document_count(), with_excerpt - 2);
}

#[test]
fn a_file_that_cannot_be_read_is_said_in_its_snippet() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![
        item(&dir, "a.txt", 0, 1),
        item(&dir, "missing.txt", 0, 1),
    ]);

    let rows = screen(&mut workspace);

    // The title and the reason both start with the path, which a narrow screen cuts short, so
    // the folder's own name is what tells the snippet apart from the readable one.
    let folder_name = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let shown = rows.iter().filter(|row| row.contains(&folder_name)).count();
    assert_eq!(shown, 2, "{rows:#?}");
}

#[test]
fn an_empty_list_makes_no_tab() {
    let mut workspace = Workspace::new(Editor::default());

    assert!(
        workspace
            .open_excerpt(ExcerptSource::Demo, Vec::new())
            .is_err()
    );
    assert_eq!(workspace.tab_count_for_test(), 1);
}

#[test]
fn every_snippet_has_a_line_above_it_with_the_name_of_its_file_whatever_the_layout_says() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 2)]);

    let rows = screen(&mut workspace);

    let a = row_of(&rows, "a.txt").unwrap();
    let b = row_of(&rows, "b.txt").unwrap();
    assert!(rows[a].contains('─') && rows[b].contains('─'), "{rows:?}");
    assert_eq!(b, a + 3, "the title, two lines, the next title: {rows:?}");
    assert!(
        rows.iter().all(|row| !row.contains('│')),
        "no side borders: {rows:?}"
    );
}

#[test]
fn the_wheel_scrolls_by_rows_and_the_cursor_moving_brings_it_back() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![
        item(&dir, "a.txt", 0, 8),
        item(&dir, "b.txt", 0, 8),
        item(&dir, "c.txt", 0, 8),
    ]);
    let rows = draw(&mut workspace, 10);
    assert!(row_of(&rows, "a0").is_some() && row_of(&rows, "b0").is_none());

    // A notch is three rows: the first lines of `a` go, its title stays.
    assert!(workspace.scroll_excerpt_at(5, 5, 1));
    let rows = draw(&mut workspace, 10);
    assert!(row_of(&rows, "a0").is_none(), "{rows:?}");
    assert!(row_of(&rows, "a3").is_some(), "{rows:?}");
    assert!(
        rows[1].contains("a.txt"),
        "the title stays on top: {rows:?}"
    );

    assert!(workspace.scroll_excerpt_at(5, 5, -1));
    let rows = draw(&mut workspace, 10);
    assert!(row_of(&rows, "a0").is_some(), "{rows:?}");

    workspace.scroll_excerpt_at(5, 5, 1);
    draw(&mut workspace, 10);
    press(&mut workspace, Motion::Right);
    let rows = draw(&mut workspace, 10);
    assert!(
        row_of(&rows, "a0").is_some(),
        "the cursor is back in view: {rows:?}"
    );
}

/// A folder with `a.txt` (lines `a0` to `a59`) and `b.txt` (`b0` to `b9`).
fn tall_folder() -> TempDir {
    let dir = folder();
    let text: String = (0..60).map(|line| format!("a{line}\n")).collect();
    fs::write(dir.path().join("a.txt"), text).unwrap();
    dir
}

#[test]
fn the_wheel_goes_through_a_snippet_taller_than_the_pane_row_by_row() {
    let dir = tall_folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 60), item(&dir, "b.txt", 0, 5)]);
    let rows = draw(&mut workspace, 12);
    assert!(row_of(&rows, "a0").is_some() && row_of(&rows, "a30").is_none());

    for _ in 0..10 {
        workspace.scroll_excerpt_at(5, 5, 1);
    }
    let rows = draw(&mut workspace, 12);
    assert!(row_of(&rows, "a30").is_some(), "{rows:?}");
    assert!(row_of(&rows, "a0 ").is_none(), "{rows:?}");
    assert!(
        rows[1].contains("a.txt (1-60)"),
        "the title stays: {rows:?}"
    );
    // No notch skipped a line: the lines shown are next to each other.
    let first = rows.iter().find_map(|row| row.trim().strip_prefix("31 a"));
    assert_eq!(first, Some("30"), "{rows:?}");

    for _ in 0..10 {
        workspace.scroll_excerpt_at(5, 5, 1);
    }
    let rows = draw(&mut workspace, 12);
    assert!(row_of(&rows, "b0").is_some(), "past the end of a: {rows:?}");

    workspace.scroll_excerpt_at(5, 5, -1);
    let rows = draw(&mut workspace, 12);
    assert!(
        row_of(&rows, "a59").is_some(),
        "back into a at its end: {rows:?}"
    );
    assert!(row_of(&rows, "b0").is_some(), "{rows:?}");
}

#[test]
fn the_cursor_going_down_a_tall_snippet_keeps_the_view_where_it_scrolled_to() {
    let dir = tall_folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 60), item(&dir, "b.txt", 0, 5)]);
    draw(&mut workspace, 12);

    for _ in 0..30 {
        press(&mut workspace, Motion::Down);
    }
    let first = draw(&mut workspace, 12);
    let second = draw(&mut workspace, 12);

    assert!(row_of(&first, "a30").is_some(), "{first:?}");
    assert_eq!(
        first, second,
        "a second frame does not jump back to the top"
    );
}

#[test]
fn the_wheel_over_a_normal_tab_is_left_to_the_editor() {
    let mut workspace = Workspace::new(Editor::default());

    assert!(!workspace.scroll_excerpt_at(5, 5, 1));
}

#[test]
fn a_click_in_another_snippet_puts_the_cursor_there() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 3, 3)]);
    let rows = screen(&mut workspace);
    let row = row_of(&rows, "b4").unwrap_or_else(|| panic!("{rows:?}"));

    workspace
        .mouse_press(4, u16::try_from(row).unwrap(), false, Clicks::Single)
        .unwrap();

    assert_eq!(cursor_in(&workspace), ("b.txt".to_owned(), 4));
    type_in_cursor(&mut workspace, "X");
    assert!(text_of(&workspace, &dir.path().join("b.txt")).contains("Xb4"));
    assert!(text_of(&workspace, &dir.path().join("a.txt")).starts_with("a0"));
}

fn refreshed(workspace: &mut Workspace, items: Vec<ExcerptItem>) {
    workspace.refresh_excerpt(items).unwrap();
}

#[test]
fn a_refresh_makes_the_snippets_again_and_keeps_the_cursor_where_it_was() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 3)]);
    screen(&mut workspace);
    press(&mut workspace, Motion::Down);
    press(&mut workspace, Motion::Down);
    press(&mut workspace, Motion::Down);
    assert_eq!(cursor_in(&workspace), ("b.txt".to_owned(), 0));

    // b now has its snippet higher up in the file, and a is gone from the list.
    refreshed(
        &mut workspace,
        vec![item(&dir, "b.txt", 0, 5), item(&dir, "c.txt", 0, 2)],
    );
    let rows = screen(&mut workspace).join("\n");

    assert_eq!(cursor_in(&workspace), ("b.txt".to_owned(), 0));
    assert!(rows.contains("b4") && rows.contains("c0"), "{rows}");
    assert!(!rows.contains("a0"), "{rows}");
}

#[test]
fn a_refresh_closes_the_documents_the_tab_no_longer_shows() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 2)]);
    screen(&mut workspace);
    let both = workspace.document_count();

    refreshed(&mut workspace, vec![item(&dir, "b.txt", 0, 2)]);

    assert_eq!(workspace.document_count(), both - 1);
}

#[test]
fn a_refresh_keeps_a_snippet_of_a_document_with_unsaved_changes_the_list_leaves_out() {
    let dir = folder();
    let a = dir.path().join("a.txt");
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 2)]);
    screen(&mut workspace);
    type_in_cursor(&mut workspace, "X");

    refreshed(&mut workspace, vec![item(&dir, "b.txt", 0, 2)]);
    let rows = screen(&mut workspace).join("\n");

    assert!(rows.contains("Xa0"), "the edit is still in sight: {rows}");
    assert!(text_of(&workspace, &a).starts_with("Xa0"));
    assert_eq!(
        cursor_in(&workspace).0,
        "a.txt",
        "the cursor stays where it was typing"
    );
}

#[test]
fn a_refresh_with_nothing_left_leaves_the_tab_as_it_was() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 2)]);
    screen(&mut workspace);

    assert!(workspace.refresh_excerpt(Vec::new()).is_err());

    let rows = screen(&mut workspace).join("\n");
    assert!(rows.contains("a0") && rows.contains("b0"), "{rows}");
}

#[test]
fn a_refresh_that_cannot_read_the_file_for_the_cursor_leaves_the_tab_as_it_was() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 0, 2)]);
    screen(&mut workspace);

    assert!(
        workspace
            .refresh_excerpt(vec![item(&dir, "missing.txt", 0, 2)])
            .is_err()
    );

    let rows = screen(&mut workspace).join("\n");
    assert!(rows.contains("a0") && rows.contains("b0"), "{rows}");
}

#[test]
fn the_title_of_a_snippet_says_its_note() {
    let dir = folder();
    let mut noted = item(&dir, "a.txt", 0, 2);
    noted.note = Some("error: mismatched types".to_owned());
    let mut workspace = excerpt_of(vec![noted, item(&dir, "b.txt", 0, 2)]);

    let rows = screen(&mut workspace);

    assert!(
        rows[1].contains("a.txt (1-2)") && rows[1].contains("error: mismatched types"),
        "{rows:?}"
    );
}

#[test]
fn the_whole_file_of_the_snippet_opens_in_an_ordinary_tab_at_the_cursor() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 2, 3), item(&dir, "b.txt", 5, 2)]);
    screen(&mut workspace);
    press(&mut workspace, Motion::Down);
    let tabs = workspace.tab_count_for_test();

    assert!(workspace.open_snippet_file());

    assert_eq!(workspace.tab_count_for_test(), tabs + 1);
    assert_eq!(cursor_in(&workspace), ("a.txt".to_owned(), 3));
    assert!(!workspace.active_is_excerpt(), "an ordinary tab");
    let rows = screen(&mut workspace).join("\n");
    assert!(
        rows.contains("a0") && rows.contains("a9"),
        "the whole file: {rows}"
    );

    // The excerpt tab is still there, and its snippet is the same document.
    workspace.previous_tab();
    assert!(workspace.active_is_excerpt());
    assert_eq!(workspace.document_count(), 3);
}

#[test]
fn opening_the_file_is_not_possible_from_an_ordinary_tab() {
    let mut workspace = Workspace::new(Editor::default());

    assert!(!workspace.open_snippet_file());
}

#[test]
fn a_click_on_the_title_line_of_a_snippet_opens_its_file_at_the_snippets_cursor() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 2), item(&dir, "b.txt", 5, 2)]);
    let rows = screen(&mut workspace);
    let title = u16::try_from(row_of(&rows, "b.txt").unwrap()).unwrap();

    workspace
        .mouse_press(3, title, false, Clicks::Single)
        .unwrap();

    assert_eq!(cursor_in(&workspace), ("b.txt".to_owned(), 5));
    assert!(!workspace.active_is_excerpt());
}

fn errors_of(items: Vec<ExcerptItem>) -> Workspace {
    let mut workspace = Workspace::new(Editor::default());
    workspace
        .open_excerpt(ExcerptSource::Errors, items)
        .unwrap();
    workspace
}

fn save(workspace: &mut Workspace, path: &Path) {
    let document = workspace.document_of_path(path).unwrap();
    workspace.save_document(document).unwrap();
}

fn problem(dir: &TempDir, name: &str, line: usize) -> (PathBuf, usize) {
    (dir.path().join(name), line)
}

#[test]
fn saving_a_file_drops_its_snippet_once_its_problems_are_gone_and_the_cursor_moves_on() {
    let dir = folder();
    let mut workspace = errors_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 3)]);
    screen(&mut workspace);
    type_in_cursor(&mut workspace, "fixed ");
    save(&mut workspace, &dir.path().join("a.txt"));

    assert!(workspace.fixed_check_due(Instant::now()));
    let dropped = workspace.drop_fixed_snippets(&[problem(&dir, "b.txt", 1)]);

    assert_eq!(dropped.snippets, 1);
    let rows = screen(&mut workspace).join("\n");
    assert!(!rows.contains("a0") && rows.contains("b0"), "{rows}");
    assert_eq!(cursor_in(&workspace).0, "b.txt", "the cursor moved on");
}

#[test]
fn a_snippet_whose_problem_is_still_there_stays_after_a_save() {
    let dir = folder();
    let mut workspace = errors_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 3)]);
    screen(&mut workspace);
    type_in_cursor(&mut workspace, "x");
    save(&mut workspace, &dir.path().join("a.txt"));

    let dropped = workspace.drop_fixed_snippets(&[problem(&dir, "a.txt", 2)]);

    assert_eq!(dropped.snippets, 0);
}

#[test]
fn only_the_snippets_of_saved_files_are_dropped() {
    let dir = folder();
    let mut workspace = errors_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 3)]);
    screen(&mut workspace);
    type_in_cursor(&mut workspace, "x");
    save(&mut workspace, &dir.path().join("a.txt"));

    // b has no problem in the list either, but it was not saved.
    let dropped = workspace.drop_fixed_snippets(&[]);

    assert_eq!(dropped.snippets, 1);
    let rows = screen(&mut workspace).join("\n");
    assert!(rows.contains("b0"), "{rows}");
}

#[test]
fn a_snippet_with_unsaved_changes_stays_even_when_its_problems_are_gone() {
    let dir = folder();
    let mut workspace = errors_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 3)]);
    screen(&mut workspace);
    type_in_cursor(&mut workspace, "x");
    save(&mut workspace, &dir.path().join("a.txt"));
    type_in_cursor(&mut workspace, "y");

    let dropped = workspace.drop_fixed_snippets(&[problem(&dir, "b.txt", 0)]);

    assert_eq!(dropped.snippets, 0);
}

#[test]
fn the_tab_closes_when_every_problem_in_it_is_fixed() {
    let dir = folder();
    let mut workspace = errors_of(vec![item(&dir, "a.txt", 0, 3)]);
    screen(&mut workspace);
    type_in_cursor(&mut workspace, "x");
    save(&mut workspace, &dir.path().join("a.txt"));
    let tabs = workspace.tab_count_for_test();

    let dropped = workspace.drop_fixed_snippets(&[]);

    assert_eq!(dropped.closed_tabs, 1);
    assert_eq!(workspace.tab_count_for_test(), tabs - 1);
}

#[test]
fn a_demo_tab_is_not_touched_by_a_save() {
    let dir = folder();
    let mut workspace = excerpt_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 3)]);
    screen(&mut workspace);
    type_in_cursor(&mut workspace, "x");
    save(&mut workspace, &dir.path().join("a.txt"));

    assert!(!workspace.fixed_check_due(Instant::now()));
    assert_eq!(workspace.drop_fixed_snippets(&[]).snippets, 0);
}

#[test]
fn the_list_is_looked_at_every_so_often_and_only_for_a_while_after_a_save() {
    let dir = folder();
    let mut workspace = errors_of(vec![item(&dir, "a.txt", 0, 3), item(&dir, "b.txt", 0, 3)]);
    screen(&mut workspace);
    assert!(
        !workspace.fixed_check_due(Instant::now()),
        "nothing was saved"
    );
    type_in_cursor(&mut workspace, "x");
    save(&mut workspace, &dir.path().join("a.txt"));

    let now = Instant::now();
    assert!(workspace.fixed_check_due(now));
    assert!(!workspace.fixed_check_due(now + Duration::from_millis(100)));
    assert!(workspace.fixed_check_due(now + Duration::from_millis(400)));
    assert!(
        !workspace.fixed_check_due(now + Duration::from_secs(120)),
        "too long ago"
    );
}

#[test]
fn no_snippet_takes_the_view_settings_not_even_the_first() {
    use crate::components::editor::display::{DisplayOptions, LineNumbers};
    let dir = folder();
    let mut workspace = Workspace::new(Editor::default());
    workspace.set_display(DisplayOptions {
        line_numbers: LineNumbers::Off,
        ..DisplayOptions::default()
    });
    workspace
        .open_excerpt(
            ExcerptSource::Demo,
            vec![item(&dir, "a.txt", 0, 1), item(&dir, "b.txt", 0, 1)],
        )
        .unwrap();

    let rows = draw(&mut workspace, 12);

    let first = rows.iter().find(|row| row.contains("a0")).unwrap();
    assert!(first.contains('1'), "{rows:?}");
}
