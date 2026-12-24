use ratatui::layout::Position;

use super::*;

fn signature(label: &str, active: Option<Range<usize>>, documentation: &str) -> Signature {
    Signature {
        label: label.to_owned(),
        parameters: active.iter().cloned().collect(),
        active: active.map(|_| 0),
        documentation: documentation.to_owned(),
        count: 1,
        index: 0,
    }
}

fn shown(signature: Signature) -> SignatureBox {
    SignatureBox::new(signature, DocumentId::new(1))
}

#[test]
fn the_active_parameter_is_its_own_run_of_the_row() {
    let rows = label_rows("f(a: u8, b: u8)", Some(9..14), 40);

    assert_eq!(
        rows,
        [vec![
            ("f(a: u8, ".to_owned(), false),
            ("b: u8".to_owned(), true),
            (")".to_owned(), false),
        ]]
    );
}

#[test]
fn a_label_wider_than_the_box_wraps_and_keeps_the_mark_across_the_break() {
    let rows = label_rows("abcdef", Some(2..5), 4);

    assert_eq!(
        rows,
        [
            vec![("ab".to_owned(), false), ("cd".to_owned(), true)],
            vec![("e".to_owned(), true), ("f".to_owned(), false)],
        ]
    );
}

#[test]
fn the_box_sits_above_the_cursor_with_the_documentation_under_the_signature() {
    let found = shown(signature("fn f(a: u8)", Some(5..10), "Does f."));

    let rows = found.drawn_rows(60, 20, Position::new(10, 10));

    assert_eq!(rows, ["fn f(a: u8)", "Does f."]);
}

#[test]
fn the_documentation_is_cut_to_what_fits_above_the_cursor() {
    let found = shown(signature("fn f()", None, "one\ntwo\nthree\nfour"));

    // Three rows above: the border takes two, the signature one; nothing is left for a rule.
    assert_eq!(found.drawn_rows(60, 20, Position::new(10, 3)), ["fn f()"]);
    // Six rows: the rule and two lines of the documentation, the last one marked as cut.
    assert_eq!(
        found.drawn_rows(60, 20, Position::new(10, 6)),
        ["fn f()", "one", "two…"]
    );
}

#[test]
fn with_no_room_above_the_box_goes_below_the_cursor() {
    let found = shown(signature("fn f()", None, "one"));

    let (area, ..) = found
        .layout(Rect::new(0, 0, 60, 20), Position::new(10, 0), None)
        .unwrap();

    assert_eq!(area.y, 1);
}

#[test]
fn a_screen_too_small_for_the_box_draws_nothing() {
    let found = shown(signature("fn f()", None, ""));

    assert!(found.drawn_rows(60, 2, Position::new(10, 1)).is_empty());
}

#[test]
fn a_box_that_fits_on_neither_side_is_cut_around_the_active_parameter() {
    let label = "f(aaaaaaaaaaaaaaa, bbbbbbbbbbbbbbb, ccccccccccccccc, dddddddddddddd)";
    let start = label.find('d').unwrap();
    let found = shown(signature(label, Some(start..start + 14), ""));
    let screen = Rect::new(0, 0, 20, 8);

    let (area, rows, _) = found.layout(screen, Position::new(0, 4), None).unwrap();

    assert!(
        area.bottom() <= screen.bottom() && area.bottom() <= 4,
        "{area:?}"
    );
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().flatten().any(|(_, active)| *active), "{rows:?}");
}

#[test]
fn the_side_of_the_suggestions_is_left_to_them() {
    let found = shown(signature("fn f()", None, ""));
    let screen = Rect::new(0, 0, 60, 20);
    let list = |y| Rect::new(0, y, 30, 5);

    // No room above and the list below: nothing is drawn.
    let none = found.layout(screen, Position::new(10, 0), Some(list(1)));
    let (area, ..) = found
        .layout(screen, Position::new(10, 10), Some(list(5)))
        .unwrap();

    assert!(none.is_none());
    assert_eq!(area.y, 11);
}
