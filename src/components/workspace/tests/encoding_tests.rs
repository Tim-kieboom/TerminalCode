use std::fs;
use std::path::{Path, PathBuf};

use crate::buffer::{Encoding, FileError, LineEnding, Position};
use crate::components::editor::Editor;
use crate::components::workspace::encoding::ReopenError;
use crate::components::workspace::{SaveOutcome, Workspace};

fn file(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn opened(path: &Path) -> Workspace {
    let mut workspace = Workspace::new(Editor::default());
    workspace.open_path(path).unwrap();
    workspace
}

fn type_at_start(workspace: &mut Workspace, text: &str) {
    workspace.with_editor(|editor| editor.insert_text(text).unwrap());
}

#[test]
fn the_status_bar_text_names_the_encoding_and_the_line_ending() {
    let (_dir, path) = file("a.txt", b"one\r\ntwo\r\n");

    let workspace = opened(&path);

    assert_eq!(workspace.active_format_label().unwrap(), "UTF-8  CRLF");
}

#[test]
fn a_bom_is_shown_and_kept_on_save() {
    let bytes = [&[0xEF, 0xBB, 0xBF][..], b"a\n"].concat();
    let (_dir, path) = file("a.txt", &bytes);
    let mut workspace = opened(&path);
    assert_eq!(workspace.active_format_label().unwrap(), "UTF-8 BOM  LF");

    type_at_start(&mut workspace, "x");
    workspace.save_active().unwrap();

    assert_eq!(
        fs::read(&path).unwrap(),
        [&[0xEF, 0xBB, 0xBF][..], b"xa\n"].concat()
    );
}

#[test]
fn a_file_that_is_not_utf8_is_not_opened_and_opens_as_another_encoding_when_asked() {
    let (_dir, path) = file("a.txt", &[b'c', b'a', b'f', 0xE9, b'\n']);
    let mut workspace = Workspace::new(Editor::default());

    let error = workspace.open_path(&path).unwrap_err();
    assert!(matches!(error, FileError::NotUtf8 { .. }));
    assert!(workspace.document_of_path(&path).is_none());

    workspace
        .open_path_as(&path, Encoding::WINDOWS_1252, false)
        .unwrap();
    assert_eq!(workspace.active_editor().buffer().text(), "café\n");
    assert_eq!(workspace.active_format_label().unwrap(), "windows-1252  LF");
}

#[test]
fn opened_read_only_it_cannot_be_edited_or_saved() {
    let (_dir, path) = file("a.txt", &[b'c', b'a', b'f', 0xE9, b'\n']);
    let mut workspace = Workspace::new(Editor::default());

    workspace
        .open_path_as(&path, Encoding::WINDOWS_1252, true)
        .unwrap();

    assert!(workspace.active_editor().buffer().is_read_only());
    assert!(
        workspace
            .with_editor(|editor| editor.insert_text("x"))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), [b'c', b'a', b'f', 0xE9, b'\n']);
}

#[test]
fn reopening_reads_the_file_again_and_refuses_with_unsaved_changes() {
    let (_dir, path) = file("a.txt", &[b'a', 0xE9, b'\n']);
    let mut workspace = Workspace::new(Editor::default());
    workspace
        .open_path_as(&path, Encoding::WINDOWS_1252, false)
        .unwrap();
    type_at_start(&mut workspace, "x");

    let refused = workspace.reopen_active_as(Encoding::from_name("iso-8859-15").unwrap());
    assert!(matches!(refused, Err(ReopenError::Unsaved)));
    assert_eq!(workspace.active_editor().buffer().text(), "xaé\n");

    workspace.save_active().unwrap();
    workspace
        .reopen_active_as(Encoding::from_name("koi8-r").unwrap())
        .unwrap();
    assert_eq!(workspace.active_editor().buffer().text(), "xaИ\n");
}

#[test]
fn reopening_as_an_encoding_the_bytes_do_not_fit_leaves_the_document_alone() {
    let (_dir, path) = file("a.txt", "héllo\n".as_bytes());
    let mut workspace = opened(&path);

    let refused = workspace.reopen_active_as(Encoding::Utf16Le);

    assert!(matches!(refused, Err(ReopenError::File(_))));
    assert_eq!(workspace.active_editor().buffer().text(), "héllo\n");
    assert_eq!(workspace.active_encoding(), Some(Encoding::Utf8));
}

#[test]
fn saving_with_an_encoding_converts_the_bytes_and_keeps_the_text() {
    let (_dir, path) = file("a.txt", "café\n".as_bytes());
    let mut workspace = opened(&path);

    let outcome = workspace.save_active_as(Encoding::Utf16Be).unwrap();

    assert_eq!(outcome, SaveOutcome::Saved);
    assert_eq!(workspace.active_encoding(), Some(Encoding::Utf16Be));
    let bytes = fs::read(&path).unwrap();
    assert_eq!(&bytes[..2], [0xFE, 0xFF]);
    assert_eq!(workspace.active_editor().buffer().text(), "café\n");
}

#[test]
fn saving_with_an_encoding_that_cannot_hold_the_text_refuses_and_changes_nothing() {
    let (_dir, path) = file("a.txt", "日本\n".as_bytes());
    let mut workspace = opened(&path);

    let error = workspace
        .save_active_as(Encoding::WINDOWS_1252)
        .unwrap_err();

    assert!(matches!(
        error,
        FileError::Unmappable {
            character: '日',
            ..
        }
    ));
    assert_eq!(fs::read(&path).unwrap(), "日本\n".as_bytes());
    assert_eq!(workspace.active_encoding(), Some(Encoding::Utf8));
}

#[test]
fn converting_line_endings_is_one_undo_step_and_the_cursor_stays() {
    let (_dir, path) = file("a.txt", b"one\ntwo\r\nthree\n");
    let mut workspace = opened(&path);
    workspace.with_editor(|editor| editor.go_to(Position::new(2, 3)));
    let before = workspace.active_editor().selections().primary().head();

    let changed = workspace.convert_line_endings(LineEnding::Crlf);

    assert_eq!(changed, Some(2));
    assert_eq!(
        workspace.active_editor().buffer().text(),
        "one\r\ntwo\r\nthree\r\n"
    );
    assert_eq!(
        workspace.active_editor().buffer().line_ending(),
        LineEnding::Crlf
    );
    assert!(workspace.active_editor().selections().primary().head().line == before.line);

    workspace.with_editor(|editor| editor.undo().unwrap());
    assert_eq!(
        workspace.active_editor().buffer().text(),
        "one\ntwo\r\nthree\n",
        "one undo gives back every line break"
    );
}

#[test]
fn converting_to_lf_and_saving_writes_lf() {
    let (_dir, path) = file("a.txt", b"one\r\ntwo\r\n");
    let mut workspace = opened(&path);

    assert_eq!(workspace.convert_line_endings(LineEnding::Lf), Some(2));
    workspace.save_active().unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"one\ntwo\n");
    assert_eq!(workspace.active_format_label().unwrap(), "UTF-8  LF");
}

#[test]
fn a_file_that_already_has_the_line_ending_changes_nothing() {
    let (_dir, path) = file("a.txt", b"one\ntwo\n");
    let mut workspace = opened(&path);

    assert_eq!(workspace.convert_line_endings(LineEnding::Lf), Some(0));
    assert!(!workspace.active_editor().buffer().is_dirty());
}
