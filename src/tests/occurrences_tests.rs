//! The places the thing at the cursor is used, marked after the cursor rests, against a fake
//! server, and once against the real rust-analyzer.

use std::sync::Arc;
use std::time::Instant;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use super::completion_tests::{Answer, Rig};
use crate::buffer::Position;
use crate::components::prepare_and_render;

const SOURCE: &str = "fn main() {\n    let x = 1;\n    let y = x;\n}\n";

fn provider() -> Value {
    json!({ "textDocumentSync": 2, "documentHighlightProvider": true })
}

/// The two places `x` is used.
fn answer() -> Answer {
    let range = |line: u32, from: u32| {
        json!({ "range": {
            "start": { "line": line, "character": from },
            "end": { "line": line, "character": from + 1 },
        }})
    };
    Arc::new(move |_| json!([range(2, 12), range(1, 8)]))
}

fn rig_with(capabilities: Value) -> Rig {
    let mut rig = Rig::start(capabilities, SOURCE, answer());
    rig.screen();
    rig
}

impl Rig {
    fn cursor_to(&mut self, line: usize, column: usize) {
        self.app
            .state_mut()
            .edit(|editor| editor.go_to(Position::new(line, column)));
        self.app.occurrences_watch();
    }

    /// Lets the cursor rest, as the loop does when its deadline comes, and takes the answer.
    fn rest(&mut self) {
        if let Some(due) = self.app.occurrences_deadline() {
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            self.app.occurrences_due();
        }
        self.pump_until(|app| app.occurrences_quiet());
    }

    fn places(&self) -> Vec<(usize, usize)> {
        self.app
            .state()
            .occurrence_marks()
            .map_or(Vec::new(), |marks| {
                marks
                    .places
                    .iter()
                    .map(|(start, _)| (start.line, start.column))
                    .collect()
            })
    }
}

#[test]
fn resting_on_a_variable_marks_every_place_it_is_used_in_the_order_of_the_text() {
    let mut rig = rig_with(provider());

    rig.cursor_to(1, 8);
    rig.rest();

    assert_eq!(rig.places(), [(1, 8), (2, 12)]);
}

#[test]
fn the_marked_places_are_drawn_in_the_themes_style_and_the_rest_is_not() {
    let mut rig = rig_with(provider());
    rig.cursor_to(1, 8);
    rig.rest();
    let marked = rig.app.state().theme().style("editor.occurrence").bg;
    assert!(marked.is_some(), "the built-in theme has the slot");

    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    terminal
        .draw(|frame| prepare_and_render(frame, rig.app.state_mut()))
        .unwrap();

    let area = rig.app.state().editor().text_area().unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(area.x + 12, area.y + 2)].style().bg, marked);
    assert_ne!(buffer[(area.x + 8, area.y + 2)].style().bg, marked);
}

#[test]
fn moving_to_another_marked_place_keeps_the_marks_and_leaving_them_takes_them_away() {
    let mut rig = rig_with(provider());
    rig.cursor_to(1, 8);
    rig.rest();

    rig.cursor_to(2, 12);
    assert_eq!(rig.places().len(), 2);
    assert!(
        rig.app.occurrences_deadline().is_none(),
        "nothing new to ask"
    );

    rig.cursor_to(0, 0);
    assert!(rig.places().is_empty());
}

#[test]
fn an_edit_takes_the_marks_away() {
    let mut rig = rig_with(provider());
    rig.cursor_to(1, 8);
    rig.rest();

    rig.type_text("z");
    rig.app.occurrences_watch();

    assert!(rig.places().is_empty());
}

#[test]
fn a_server_without_highlights_is_not_asked() {
    let mut rig = rig_with(json!({ "textDocumentSync": 2 }));

    rig.cursor_to(1, 8);

    assert!(rig.app.occurrences_deadline().is_none());
}

#[cfg(unix)]
#[test]
#[ignore = "needs rust-analyzer on the PATH; run by hand"]
fn real_rust_analyzer_marks_the_variable_and_not_the_other_of_the_same_name() {
    use std::time::Duration;

    let source = "fn a() {\n    let x = 1;\n    let _ = x;\n}\n\nfn main() {\n    let x = 2;\n    let _ = x;\n}\n";
    let mut rig = Rig::real(source);
    rig.cursor_to(1, 8);

    // The server may still be loading and say nothing at first: ask until it answers.
    let deadline = Instant::now() + Duration::from_secs(120);
    while rig.places().is_empty() {
        assert!(Instant::now() < deadline, "no places");
        rig.screen();
        rig.cursor_to(0, 0);
        rig.cursor_to(1, 8);
        std::thread::sleep(Duration::from_millis(300));
        rig.app.occurrences_due();
        let tried = Instant::now() + Duration::from_secs(5);
        while Instant::now() < tried && !rig.app.occurrences_quiet() {
            while let Ok(event) = rig.events.try_recv() {
                rig.app.handle_event(event);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    assert_eq!(rig.places(), [(1, 8), (2, 12)]);
}
