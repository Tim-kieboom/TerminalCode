//! The marks on whitespace, the kinds of line numbers and the column guides.

use ratatui::backend::TestBackend;
use ratatui::{Frame, Terminal};

use crate::app::state::AppState;
use crate::buffer::{Buffer, Position};
use crate::components::editor::Editor;
use crate::components::editor::display::{DisplayOptions, LineNumbers, RenderWhitespace};
use crate::settings::Settings;
use crate::ui::ComponentKind;
use crate::ui::Render;
use crate::ui::layout::Placement;

fn state_with(text: &str, display: DisplayOptions) -> AppState {
    let mut state = AppState::new(Editor::new(Buffer::from_text(text)));
    state.workspace_mut().set_display(display);
    state
}

/// The rows of the text, below the title and its rule.
fn draw(state: &mut AppState) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(30, 8)).unwrap();
    terminal
        .draw(|frame: &mut Frame| {
            let placement = Placement::new(ComponentKind::Editor, frame.area());
            state.workspace_mut().prepare(&placement);
            state.workspace().render(frame, state, &placement);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    (2..6)
        .map(|y| (1..29).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

fn whitespace(mode: RenderWhitespace) -> DisplayOptions {
    DisplayOptions {
        whitespace: mode,
        ..DisplayOptions::default()
    }
}

fn numbers(line_numbers: LineNumbers) -> DisplayOptions {
    DisplayOptions {
        line_numbers,
        ..DisplayOptions::default()
    }
}

fn rulers(columns: &[u16]) -> DisplayOptions {
    DisplayOptions {
        rulers: columns.into(),
        ..DisplayOptions::default()
    }
}

const TEXT: &str = "\ta b  \nc d";

#[test]
fn no_whitespace_is_marked_by_default() {
    let rows = draw(&mut state_with(TEXT, DisplayOptions::default()));

    assert!(rows[0].starts_with("  1     a b  "), "{rows:?}");
}

#[test]
fn every_space_and_tab_is_marked() {
    let rows = draw(&mut state_with(TEXT, whitespace(RenderWhitespace::All)));

    assert!(rows[0].starts_with("  1 →   a·b··"), "{rows:?}");
    assert!(rows[1].starts_with("  2 c·d "), "{rows:?}");
}

#[test]
fn only_tabs_are_marked() {
    let rows = draw(&mut state_with(TEXT, whitespace(RenderWhitespace::Tabs)));

    assert!(rows[0].starts_with("  1 →   a b  "), "{rows:?}");
}

#[test]
fn only_the_spaces_at_the_end_of_a_line_are_marked() {
    let rows = draw(&mut state_with(
        TEXT,
        whitespace(RenderWhitespace::Trailing),
    ));

    assert!(rows[0].starts_with("  1     a b··"), "{rows:?}");
}

#[test]
fn marks_are_in_the_right_cells_after_wide_and_multibyte_characters() {
    let rows = draw(&mut state_with(
        "é 漢 x ",
        whitespace(RenderWhitespace::Trailing),
    ));
    let all = draw(&mut state_with("é 漢 x", whitespace(RenderWhitespace::All)));

    assert!(rows[0].ends_with(' ') && rows[0].contains("x·"), "{rows:?}");
    assert_eq!(rows[0].matches('·').count(), 1, "{rows:?}");
    assert_eq!(all[0].matches('·').count(), 2, "{all:?}");
}

#[test]
fn relative_numbers_count_from_the_cursor_line_which_keeps_its_own() {
    let mut state = state_with("a\nb\nc\nd", numbers(LineNumbers::Relative));
    state.edit(|editor| editor.go_to(Position::new(2, 0)));

    let rows = draw(&mut state);

    let starts: Vec<&str> = rows.iter().map(|row| &row[..4]).collect();
    assert_eq!(starts, ["  2 ", "  1 ", "  3 ", "  1 "]);
}

#[test]
fn without_numbers_only_the_column_of_the_marks_is_left() {
    let rows = draw(&mut state_with("hello", numbers(LineNumbers::Off)));

    assert!(rows[0].starts_with(" hello"), "{rows:?}");
}

#[test]
fn a_ruler_is_drawn_after_its_column_where_there_is_no_text() {
    let rows = draw(&mut state_with("ab\nabcdefgh", rulers(&[4])));

    // Four cells of gutter, then four columns, then the guide.
    assert_eq!(rows[0].chars().nth(8), Some('│'), "{rows:?}");
    assert_eq!(rows[1].chars().nth(8), Some('e'), "text wins: {rows:?}");
}

#[test]
fn a_ruler_past_the_width_is_not_drawn() {
    let rows = draw(&mut state_with("ab", rulers(&[500])));

    assert!(!rows.concat().contains('│'), "{rows:?}");
}

#[test]
fn a_ruler_does_not_overwrite_the_second_cell_of_a_wide_character() {
    let rows = draw(&mut state_with("abc漢", rulers(&[4])));

    assert!(!rows[0].contains('│'), "{rows:?}");
}

#[test]
fn a_tab_opened_later_has_the_settings_too() {
    let mut state = state_with("a b", whitespace(RenderWhitespace::All));
    state.workspace_mut().new_file();

    state.edit(|editor| editor.type_text("x y")).unwrap();
    let rows = draw(&mut state);

    assert!(rows.concat().contains("x·y"), "{rows:?}");
}

#[test]
fn the_settings_are_read_from_the_file() {
    let settings = Settings::parse(
        r#"{ "render_whitespace": "trailing", "line_numbers": "relative", "rulers": [80, 100] }"#,
    )
    .unwrap()
    .settings;

    assert_eq!(
        settings.display_options(),
        DisplayOptions {
            whitespace: RenderWhitespace::Trailing,
            line_numbers: LineNumbers::Relative,
            rulers: [80, 100].into(),
        }
    );
}

#[test]
fn a_value_that_is_not_one_of_the_choices_is_refused() {
    for source in [
        r#"{ "render_whitespace": "some" }"#,
        r#"{ "line_numbers": true }"#,
        r#"{ "rulers": [-1] }"#,
    ] {
        assert!(Settings::parse(source).is_err(), "{source}");
    }
}

#[test]
fn the_column_of_the_marks_can_be_clicked_without_numbers() {
    let mut state = state_with("a\nb", numbers(LineNumbers::Off));
    draw(&mut state);

    // The pane's border is column 0; the first line of the text is on row 2.
    let found = state.workspace().gutter_marker_at(1, 2);

    assert_eq!(found.map(|(_, line)| line), Some(0));
}
