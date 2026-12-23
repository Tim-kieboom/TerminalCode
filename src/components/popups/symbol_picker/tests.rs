use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use super::{Item, Scope, SymbolPicker};
use crate::lsp::{Location, LspPosition};
use crate::ui::theme::{Theme, ThemeVariant};

fn item(name: &str, depth: usize) -> Item {
    let at = LspPosition {
        line: 3,
        character: 0,
    };
    Item {
        name: name.to_owned(),
        kind: "function",
        detail: String::new(),
        depth,
        location: Location {
            uri: format!("file:///p/{name}.rs"),
            start: at,
            end: at,
        },
    }
}

fn names(picker: &SymbolPicker) -> Vec<&str> {
    picker.visible().map(|item| item.name.as_str()).collect()
}

fn type_text(picker: &mut SymbolPicker, text: &str) {
    for c in text.chars() {
        picker.insert(c);
    }
}

fn file() -> SymbolPicker {
    let items = ["Shape", "area", "perimeter", "main"]
        .into_iter()
        .map(|name| item(name, usize::from(name == "area" || name == "perimeter")))
        .collect();
    SymbolPicker::file(items, 2)
}

#[test]
fn the_symbol_the_cursor_is_in_is_selected_first_in_document_order() {
    let picker = file();

    assert_eq!(names(&picker), ["Shape", "area", "perimeter", "main"]);
    assert_eq!(picker.selected_item().unwrap().name, "perimeter");
}

#[test]
fn typing_narrows_a_file_by_a_fuzzy_match_and_selects_the_best() {
    let mut picker = file();

    type_text(&mut picker, "ar");

    assert_eq!(names(&picker), ["area"]);
    assert_eq!(picker.selected(), 0);

    picker.clear_query();
    assert_eq!(picker.visible().count(), 4);
    assert_eq!(picker.selected_item().unwrap().name, "perimeter");
}

#[test]
fn a_home_past_the_end_selects_the_last_and_an_empty_file_selects_nothing() {
    let picker = SymbolPicker::file(vec![item("a", 0)], 9);
    assert_eq!(picker.selected_item().unwrap().name, "a");

    let picker = SymbolPicker::file(Vec::new(), 0);
    assert!(picker.selected_item().is_none());
}

#[test]
fn the_selection_stays_inside_the_list() {
    let mut picker = file();

    for _ in 0..10 {
        picker.select_next();
    }
    assert_eq!(picker.selected(), 3);
    for _ in 0..10 {
        picker.select_previous();
    }
    assert_eq!(picker.selected(), 0);
}

#[test]
fn the_project_is_not_narrowed_here_the_server_answer_is_shown_as_it_came() {
    let mut picker = SymbolPicker::project();
    assert_eq!(picker.scope(), Scope::Project);
    assert!(picker.typed_at().is_none());

    type_text(&mut picker, "xyz");
    assert!(picker.typed_at().is_some(), "the query waits to be sent");
    picker.sent();
    assert!(picker.typed_at().is_none());

    picker.set_items(vec![item("Zed", 0), item("alpha", 0)]);

    assert_eq!(names(&picker), ["Zed", "alpha"]);
    assert_eq!(picker.selected(), 0);
}

#[test]
fn typing_again_after_sending_asks_to_send_again() {
    let mut picker = SymbolPicker::project();
    type_text(&mut picker, "a");
    picker.sent();

    picker.insert('b');

    assert!(picker.typed_at().is_some());
    assert_eq!(picker.query(), "ab");
}

fn screen(picker: &SymbolPicker) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    terminal
        .draw(|frame| picker.render(frame, &Theme::built_in(ThemeVariant::Dark)))
        .unwrap();
    terminal.backend().to_string()
}

#[test]
fn a_row_shows_its_name_indented_by_its_depth_and_its_kind() {
    let text = screen(&file());

    assert!(text.contains("Go to Symbol in File"), "{text}");
    assert!(text.contains(" Shape"), "{text}");
    assert!(
        text.contains("   area"),
        "the nested one is indented: {text}"
    );
    assert!(text.contains("function"), "{text}");
}

#[test]
fn an_empty_project_picker_says_what_to_do_then_that_it_is_searching() {
    let mut picker = SymbolPicker::project();
    assert!(screen(&picker).contains("type to search the symbols of the project"));

    type_text(&mut picker, "a");
    picker.sent();
    assert!(screen(&picker).contains("searching..."));

    picker.set_items(Vec::new());
    assert!(screen(&picker).contains("no symbol found"));
}

#[test]
fn a_row_is_found_from_a_screen_cell() {
    let picker = file();
    let screen = Rect::new(0, 0, 100, 20);
    let list_top = (0..20)
        .find(|&row| picker.row_at(screen, 50, row).is_some())
        .expect("a row on the screen");

    assert_eq!(picker.row_at(screen, 50, list_top), Some(0));
    assert_eq!(picker.row_at(screen, 50, list_top + 3), Some(3));
    assert_eq!(picker.row_at(screen, 50, list_top + 4), None);
    assert!(picker.contains(screen, 50, list_top));
    assert!(!picker.contains(screen, 0, 19));
}
