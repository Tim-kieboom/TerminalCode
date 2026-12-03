use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crossterm::event::{Event as InputEvent, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use tokio::sync::mpsc;

use crate::app::App;
use crate::components::prepare_and_render;
use crate::event::Event;
use crate::initial_state;

/// The default theme's keyword color.
pub(super) const KEYWORD: Color = Color::Rgb(0x56, 0x9c, 0xd6);

/// An app wired to an event channel, as in the real app, so that the syntax
/// worker has somewhere to send its answers.
pub(super) struct Rig {
    pub(super) app: App,
    pub(super) events: mpsc::Receiver<Event>,
}

fn app_with(dir: &Path, name: &str, text: &str) -> Rig {
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    let (tx, events) = mpsc::channel(256);
    let app = App::new(initial_state(&[path]).unwrap()).with_events(tx);
    Rig { app, events }
}

/// Draws, then keeps taking the worker's answers and drawing until it owes
/// none, and returns the last frame.
pub(super) fn draw(rig: &mut Rig) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        terminal
            .draw(|frame| prepare_and_render(frame, rig.app.state_mut()))
            .unwrap();
        if !rig.app.state().workspace().highlights_pending() {
            return terminal;
        }
        loop {
            assert!(
                Instant::now() < deadline,
                "the syntax worker never answered"
            );
            match rig.events.try_recv() {
                Ok(event @ Event::Highlighted(_)) => {
                    rig.app.handle_event(event);
                    break;
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }
}

fn key(rig: &mut Rig, code: KeyCode, modifiers: KeyModifiers) {
    rig.app
        .handle_input(InputEvent::Key(KeyEvent::new(code, modifiers)));
}

/// The color of the first character of `text`, which has to be on the screen exactly once: the
/// menus and bars around the editor have words of their own, and a lookup that took the first
/// place would read the wrong cell once one of them says the same.
pub(super) fn color_of(terminal: &Terminal<TestBackend>, text: &str) -> Option<Color> {
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    let cells = &buffer.content;
    let mut found = Vec::new();
    for row in 0..usize::from(buffer.area.height) {
        let line: String = (0..width)
            .map(|col| cells[row * width + col].symbol())
            .collect();
        for (byte, _) in line.match_indices(text) {
            found.push((row, line[..byte].chars().count()));
        }
    }
    match found.as_slice() {
        [(row, col)] => cells[row * width + col].fg.into(),
        [] => panic!("{text:?} is not on screen"),
        _ => panic!(
            "{text:?} is on screen {} times, at (row, column) {found:?}: say a word that is there once",
            found.len()
        ),
    }
}

#[test]
fn rust_keywords_are_drawn_in_the_theme_color() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.rs", "fn main() {}\n");

    let terminal = draw(&mut rig);

    assert_eq!(color_of(&terminal, "fn main"), Some(KEYWORD));
}

#[test]
fn text_in_a_file_of_no_known_language_stays_plain() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.txt", "fn main() {}\n");

    let terminal = draw(&mut rig);

    assert_ne!(color_of(&terminal, "fn main"), Some(KEYWORD));
}

#[test]
fn typing_recolors_the_new_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.rs", "\n");
    draw(&mut rig);

    for c in "fn".chars() {
        key(&mut rig, KeyCode::Char(c), KeyModifiers::NONE);
    }
    let terminal = draw(&mut rig);

    assert_eq!(color_of(&terminal, "fn"), Some(KEYWORD));
}

#[test]
fn a_selection_keeps_the_syntax_color_of_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.rs", "fn main() {}\n");
    draw(&mut rig);

    key(&mut rig, KeyCode::Char('a'), KeyModifiers::CONTROL);
    let terminal = draw(&mut rig);

    assert_eq!(color_of(&terminal, "fn main"), Some(KEYWORD));
}

#[test]
fn text_scrolled_into_view_is_colored_too() {
    let dir = tempfile::tempdir().unwrap();
    let text: String = (0..300).map(|n| format!("fn f{n}() {{}}\n")).collect();
    let mut rig = app_with(dir.path(), "a.rs", &text);
    draw(&mut rig);

    key(&mut rig, KeyCode::End, KeyModifiers::CONTROL);
    let terminal = draw(&mut rig);

    assert_eq!(color_of(&terminal, "fn f299"), Some(KEYWORD));
}

#[test]
fn a_second_pane_scrolled_elsewhere_is_colored_as_well() {
    let dir = tempfile::tempdir().unwrap();
    let text: String = (0..300).map(|n| format!("fn f{n}() {{}}\n")).collect();
    let mut rig = app_with(dir.path(), "a.rs", &text);
    draw(&mut rig);
    // Split, then send the focused (new) pane to the end of the file.
    key(&mut rig, KeyCode::Char('k'), KeyModifiers::CONTROL);
    key(&mut rig, KeyCode::Right, KeyModifiers::NONE);
    key(&mut rig, KeyCode::End, KeyModifiers::CONTROL);

    let terminal = draw(&mut rig);

    assert_eq!(color_of(&terminal, "fn f0()"), Some(KEYWORD), "left pane");
    assert_eq!(color_of(&terminal, "fn f299"), Some(KEYWORD), "right pane");
}

#[test]
fn typing_reparses_from_the_previous_tree_instead_of_from_scratch() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.rs", "fn main() {}\n");
    draw(&mut rig);

    for c in "abc".chars() {
        key(&mut rig, KeyCode::Char(c), KeyModifiers::NONE);
        draw(&mut rig);
    }

    let parses = rig.app.state().workspace().active_parses();
    assert_eq!(parses.full, 1, "only the first parse is from scratch");
    assert_eq!(parses.incremental, 3);
}

#[test]
fn undo_is_reparsed_incrementally_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.rs", "fn main() {}\n");
    draw(&mut rig);
    key(&mut rig, KeyCode::Char('x'), KeyModifiers::NONE);
    draw(&mut rig);

    key(&mut rig, KeyCode::Char('z'), KeyModifiers::CONTROL);
    let terminal = draw(&mut rig);

    assert_eq!(rig.app.state().workspace().active_parses().full, 1);
    assert_eq!(color_of(&terminal, "fn main"), Some(KEYWORD));
}

/// One frame, without waiting for the syntax worker.
fn draw_now(rig: &mut Rig) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| prepare_and_render(frame, rig.app.state_mut()))
        .unwrap();
    terminal
}

#[test]
fn colors_stay_on_their_text_while_the_worker_is_still_parsing() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.rs", "fn main() {}\n");
    draw(&mut rig);

    // Indent the line. The worker's answer is never taken in this test, so
    // what is on screen comes only from moving the old spans along.
    key(&mut rig, KeyCode::Home, KeyModifiers::NONE);
    for _ in 0..4 {
        key(&mut rig, KeyCode::Char(' '), KeyModifiers::NONE);
    }
    let terminal = draw_now(&mut rig);

    assert_eq!(color_of(&terminal, "fn main"), Some(KEYWORD));
}

#[test]
fn a_document_that_is_closed_is_forgotten_by_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.rs", "fn main() {}\n");
    draw(&mut rig);

    key(&mut rig, KeyCode::Char('w'), KeyModifiers::CONTROL);
    let terminal = draw(&mut rig);

    assert!(!rig.app.state().workspace().highlights_pending());
    drop(terminal);
}

/// The default theme's color for numbers, constants and booleans.
const CONSTANT: Color = Color::Rgb(0x56, 0x9c, 0xd6);

#[test]
fn a_json_file_is_colored_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = app_with(dir.path(), "a.json", "{\"on\": true}\n");

    let terminal = draw(&mut rig);

    assert_eq!(color_of(&terminal, "true"), Some(CONSTANT));
}

#[test]
fn a_markdown_file_gets_inline_colors_from_the_second_grammar() {
    let dir = tempfile::tempdir().unwrap();
    // Words that nothing else on the screen (the menus, the bars) says, since `color_of` takes
    // the first place the text is on the screen.
    let mut rig = app_with(dir.path(), "a.md", "# Title\n\nSome `quokka` and zebra.\n");

    let terminal = draw(&mut rig);

    let code = color_of(&terminal, "quokka");
    assert_eq!(code, Some(Color::Rgb(0xce, 0x91, 0x78)));
    assert_ne!(color_of(&terminal, "zebra"), code);
}
