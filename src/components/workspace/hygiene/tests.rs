use super::*;

const BOTH: SaveHygiene = SaveHygiene {
    trim_trailing_whitespace: true,
    insert_final_newline: true,
};
const TRIM: SaveHygiene = SaveHygiene {
    trim_trailing_whitespace: true,
    insert_final_newline: false,
};
const NEWLINE: SaveHygiene = SaveHygiene {
    trim_trailing_whitespace: false,
    insert_final_newline: true,
};

/// `text` after the replacements of `hygiene` are made.
fn tidied(hygiene: SaveHygiene, text: &str, line_ending: &str) -> String {
    let mut out = text.to_owned();
    for (range, written) in hygiene.plan(text, line_ending).into_iter().rev() {
        out.replace_range(range, &written);
    }
    out
}

#[test]
fn nothing_is_on_by_default() {
    assert!(!SaveHygiene::default().is_on());
    assert!(
        SaveHygiene::default().plan("a  \nb", "\n").is_empty(),
        "an off setting changes nothing"
    );
}

#[test]
fn trailing_spaces_and_tabs_go_and_the_inside_of_a_line_stays() {
    assert_eq!(tidied(TRIM, "a b \t \n  c\t\n\nd  ", "\n"), "a b\n  c\n\nd");
}

#[test]
fn a_line_of_only_whitespace_becomes_an_empty_line() {
    assert_eq!(tidied(TRIM, "a\n   \nb\n", "\n"), "a\n\nb\n");
}

#[test]
fn trimming_leaves_a_carriage_return_where_it_is() {
    assert_eq!(tidied(TRIM, "a \r\nb\t\r\n", "\r\n"), "a\r\nb\r\n");
}

#[test]
fn a_tidy_text_has_nothing_to_replace() {
    assert!(BOTH.plan("a\nb\n", "\n").is_empty());
    assert!(BOTH.plan("", "\n").is_empty(), "an empty file stays empty");
}

#[test]
fn a_file_without_a_final_newline_gets_the_line_ending_it_uses() {
    assert_eq!(tidied(NEWLINE, "a\nb", "\n"), "a\nb\n");
    assert_eq!(tidied(NEWLINE, "a\r\nb", "\r\n"), "a\r\nb\r\n");
}

#[test]
fn the_final_newline_does_not_trim_by_itself() {
    assert_eq!(tidied(NEWLINE, "a  \nb  ", "\n"), "a  \nb  \n");
}

#[test]
fn the_last_line_is_trimmed_and_ended_in_one_replacement() {
    let plan = BOTH.plan("a\nb  ", "\n");
    assert_eq!(plan, [(3..5, "\n".to_owned())]);
    assert_eq!(tidied(BOTH, "a\nb  ", "\n"), "a\nb\n");
}

#[test]
fn a_last_line_of_only_whitespace_is_not_given_a_newline() {
    // "a\n   " is "a\n" once trimmed: it ends with a line ending already.
    assert_eq!(tidied(BOTH, "a\n   ", "\n"), "a\n");
    assert_eq!(tidied(NEWLINE, "\n", "\n"), "\n");
}

#[test]
fn a_byte_moves_with_the_replacements_before_it() {
    let replacements = [(3..5, ""), (9..9, "\n")];
    assert_eq!(moved_by(0, &replacements), 0);
    assert_eq!(moved_by(3, &replacements), 3, "the start stays");
    assert_eq!(moved_by(4, &replacements), 3, "inside the removed text");
    assert_eq!(moved_by(5, &replacements), 3, "the end of removed text");
    assert_eq!(moved_by(7, &replacements), 5);
    assert_eq!(
        moved_by(9, &replacements),
        7,
        "before a line ending written at it"
    );
}
