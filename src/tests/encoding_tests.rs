//! Encodings from the keys: the question a file that is not UTF-8 asks, the list of encodings,
//! the status bar and the line ending commands.

use std::fs;

use crossterm::event::{Event as InputEvent, KeyCode, KeyEvent, KeyModifiers};

use super::support::screen;
use crate::app::App;
use crate::app::state::{AppState, Popup};
use crate::buffer::Buffer;
use crate::components::editor::Editor;
use crate::event::action::Action;

const CAFE_1252: [u8; 5] = [b'c', b'a', b'f', 0xE9, b'\n'];

struct Rig {
    app: App,
    dir: tempfile::TempDir,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("latin.txt"), CAFE_1252).unwrap();
    fs::write(dir.path().join("plain.txt"), "plain\r\ntext\r\n").unwrap();
    let mut state = AppState::new(Editor::new(Buffer::default()));
    state.open_project(dir.path()).unwrap();
    Rig {
        app: App::new(state),
        dir,
    }
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_input(InputEvent::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn open(rig: &mut Rig, name: &str) {
    rig.app.do_action(Action::OpenFile);
    for c in name.chars() {
        press(&mut rig.app, KeyCode::Char(c));
    }
    press(&mut rig.app, KeyCode::Enter);
}

fn told(app: &App) -> String {
    app.state().notifications().texts().join("|")
}

fn picker_is_open(app: &App) -> bool {
    matches!(app.state().popup(), Popup::EncodingPicker(_))
}

fn text(app: &App) -> String {
    app.state().editor().buffer().text()
}

#[test]
fn a_file_that_is_not_utf8_asks_what_to_do_and_opens_nothing_until_answered() {
    let mut rig = rig();

    open(&mut rig, "latin.txt");

    assert!(picker_is_open(&rig.app));
    let drawn = screen(&mut rig.app);
    assert!(drawn.contains("latin.txt is not UTF-8"), "{drawn}");
    assert!(drawn.contains("Open as windows-1252, read-only"), "{drawn}");
    assert!(
        rig.app
            .state()
            .workspace()
            .document_of_path(&rig.dir.path().join("latin.txt"))
            .is_none()
    );
}

#[test]
fn the_first_answer_opens_it_read_only_as_windows_1252() {
    let mut rig = rig();
    open(&mut rig, "latin.txt");

    press(&mut rig.app, KeyCode::Enter);

    assert!(!picker_is_open(&rig.app));
    assert_eq!(text(&rig.app), "café\n");
    assert!(rig.app.state().editor().buffer().is_read_only());
    assert!(screen(&mut rig.app).contains("windows-1252  LF"));
    assert_eq!(
        fs::read(rig.dir.path().join("latin.txt")).unwrap(),
        CAFE_1252
    );
}

#[test]
fn cancel_leaves_the_file_unopened() {
    let mut rig = rig();
    open(&mut rig, "latin.txt");

    press(&mut rig.app, KeyCode::Char('3'));

    assert!(!picker_is_open(&rig.app));
    assert!(
        rig.app
            .state()
            .workspace()
            .document_of_path(&rig.dir.path().join("latin.txt"))
            .is_none()
    );
}

#[test]
fn choosing_an_encoding_opens_it_editable() {
    let mut rig = rig();
    open(&mut rig, "latin.txt");

    press(&mut rig.app, KeyCode::Char('2'));
    assert!(screen(&mut rig.app).contains("Open with encoding"));
    // The list starts with the Unicode ones; windows-1252 is the fifth.
    press(&mut rig.app, KeyCode::Char('5'));

    assert_eq!(text(&rig.app), "café\n");
    assert!(!rig.app.state().editor().buffer().is_read_only());
}

#[test]
fn reopen_with_encoding_lists_them_with_the_current_one_marked_and_reads_again() {
    let mut rig = rig();
    open(&mut rig, "plain.txt");

    rig.app.do_action(Action::ReopenWithEncoding);
    let drawn = screen(&mut rig.app);
    assert!(drawn.contains("Reopen with encoding"), "{drawn}");
    assert!(drawn.contains("● UTF-8"), "{drawn}");
    press(&mut rig.app, KeyCode::Char('2'));

    assert_eq!(
        text(&rig.app),
        "plain\r\ntext\r\n",
        "a BOM-less file read as UTF-8 BOM has none to drop"
    );
    assert!(told(&rig.app).contains("read again as UTF-8 BOM"));
}

#[test]
fn reopening_a_modified_file_says_to_save_first() {
    let mut rig = rig();
    open(&mut rig, "plain.txt");
    press(&mut rig.app, KeyCode::Char('x'));

    rig.app.do_action(Action::ReopenWithEncoding);
    press(&mut rig.app, KeyCode::Char('2'));

    assert!(
        told(&rig.app).contains("unsaved changes"),
        "{}",
        told(&rig.app)
    );
}

#[test]
fn save_with_encoding_writes_the_bytes_and_the_status_bar_follows() {
    let mut rig = rig();
    open(&mut rig, "plain.txt");

    rig.app.do_action(Action::SaveWithEncoding);
    press(&mut rig.app, KeyCode::Char('3'));

    let bytes = fs::read(rig.dir.path().join("plain.txt")).unwrap();
    assert_eq!(&bytes[..2], [0xFF, 0xFE]);
    assert!(screen(&mut rig.app).contains("UTF-16 LE  CRLF"));
}

#[test]
fn a_character_the_encoding_cannot_hold_is_said_and_nothing_is_written() {
    let mut rig = rig();
    fs::write(rig.dir.path().join("jp.txt"), "日本\n").unwrap();
    open(&mut rig, "jp.txt");

    rig.app.do_action(Action::SaveWithEncoding);
    press(&mut rig.app, KeyCode::Char('5'));

    assert!(
        told(&rig.app).contains("cannot be written as windows-1252"),
        "{}",
        told(&rig.app)
    );
    assert_eq!(
        fs::read(rig.dir.path().join("jp.txt")).unwrap(),
        "日本\n".as_bytes()
    );
}

#[test]
fn the_line_ending_commands_convert_and_say_how_many() {
    let mut rig = rig();
    open(&mut rig, "plain.txt");

    rig.app.do_action(Action::ConvertToLf);

    assert_eq!(text(&rig.app), "plain\ntext\n");
    assert!(told(&rig.app).contains("2 line breaks are now LF"));
    assert!(screen(&mut rig.app).contains("UTF-8  LF"));

    rig.app.do_action(Action::ConvertToLf);
    assert!(told(&rig.app).contains("already ends with LF"));
}

#[test]
fn the_palette_lists_the_commands() {
    let titles: Vec<_> = Action::palette_actions()
        .iter()
        .filter_map(|action| action.title())
        .collect();

    for wanted in [
        "File: Reopen with Encoding...",
        "File: Save with Encoding...",
        "Edit: Convert Line Endings to LF",
        "Edit: Convert Line Endings to CRLF",
    ] {
        assert!(titles.contains(&wanted), "{wanted}");
    }
}

/// `ctrl+k f`, then `letter`.
fn format_chord(app: &mut App, letter: char) {
    app.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Char('k'),
        KeyModifiers::CONTROL,
    )));
    press(app, KeyCode::Char('f'));
    press(app, KeyCode::Char(letter));
}

#[test]
fn ctrl_k_f_then_l_or_c_converts_the_line_endings() {
    let mut rig = rig();
    open(&mut rig, "plain.txt");

    format_chord(&mut rig.app, 'l');
    assert_eq!(text(&rig.app), "plain\ntext\n");
    format_chord(&mut rig.app, 'c');
    assert_eq!(text(&rig.app), "plain\r\ntext\r\n");
}

#[test]
fn ctrl_k_f_then_r_or_s_opens_the_list_of_encodings() {
    for letter in ['r', 's'] {
        let mut rig = rig();
        open(&mut rig, "plain.txt");

        format_chord(&mut rig.app, letter);

        assert!(picker_is_open(&rig.app), "after ctrl+k f {letter}");
    }
}
