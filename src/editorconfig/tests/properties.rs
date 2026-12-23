use std::fs;
use std::path::PathBuf;

use crate::editorconfig::{EditorConfig, IndentSize, Properties, Style};

/// What the `files` (farthest first, each in a folder) say about `file`.
fn said(file: &str, files: &[(&str, &str)]) -> Properties {
    let parsed: Vec<(PathBuf, EditorConfig)> = files
        .iter()
        .map(|(dir, text)| (PathBuf::from(dir), EditorConfig::parse(text)))
        .collect();
    Properties::resolved(
        &PathBuf::from(file),
        parsed.iter().map(|(dir, file)| (dir, file)),
    )
}

#[test]
fn a_section_that_matches_says_its_properties() {
    let properties = said(
        "/p/src/main.rs",
        &[(
            "/p",
            "root = true\n[*.rs]\nindent_style = space\nindent_size = 2\ntrim_trailing_whitespace = true\ninsert_final_newline = false\n",
        )],
    );

    assert_eq!(properties.indent_style, Some(Style::Space));
    assert_eq!(properties.indent_size, Some(IndentSize::Width(2)));
    assert_eq!(properties.trim_trailing_whitespace, Some(true));
    assert_eq!(properties.insert_final_newline, Some(false));
}

#[test]
fn a_section_that_does_not_match_says_nothing() {
    let properties = said("/p/a.py", &[("/p", "[*.rs]\nindent_style = tab\n")]);

    assert_eq!(properties, Properties::default());
}

#[test]
fn a_later_section_wins_over_an_earlier_one() {
    let text = "[*]\nindent_size = 4\ntrim_trailing_whitespace = true\n[*.md]\ntrim_trailing_whitespace = false\n";

    let md = said("/p/a.md", &[("/p", text)]);
    let rs = said("/p/a.rs", &[("/p", text)]);

    assert_eq!(md.trim_trailing_whitespace, Some(false));
    assert_eq!(md.indent_size, Some(IndentSize::Width(4)));
    assert_eq!(rs.trim_trailing_whitespace, Some(true));
}

#[test]
fn a_nearer_file_wins_over_a_farther_one() {
    let properties = said(
        "/p/sub/a.rs",
        &[
            ("/p", "[*]\nindent_style = space\nindent_size = 4\n"),
            ("/p/sub", "[*]\nindent_style = tab\n"),
        ],
    );

    assert_eq!(properties.indent_style, Some(Style::Tab));
    assert_eq!(
        properties.indent_size,
        Some(IndentSize::Width(4)),
        "what the nearer one does not say, the farther one does"
    );
}

#[test]
fn the_globs_of_a_file_are_from_its_own_folder() {
    let files = [(
        "/p/sub",
        "[a.rs]\nindent_size = 2\n[/b.rs]\nindent_size = 3\n[x/c.rs]\nindent_size = 5\n",
    )];

    assert_eq!(
        said("/p/sub/a.rs", &files).indent_size,
        Some(IndentSize::Width(2))
    );
    assert_eq!(
        said("/p/sub/b.rs", &files).indent_size,
        Some(IndentSize::Width(3))
    );
    assert_eq!(
        said("/p/sub/x/c.rs", &files).indent_size,
        Some(IndentSize::Width(5))
    );
    assert_eq!(
        said("/p/other/a.rs", &files),
        Properties::default(),
        "not below that folder"
    );
}

#[test]
fn unset_takes_a_property_back_to_not_said() {
    let properties = said(
        "/p/a.rs",
        &[(
            "/p",
            "[*]\nindent_size = 4\nindent_style = tab\n[*.rs]\nindent_size = unset\n",
        )],
    );

    assert_eq!(properties.indent_size, None);
    assert_eq!(properties.indent_style, Some(Style::Tab));
}

#[test]
fn values_and_keys_are_read_in_any_case_and_a_bad_value_is_ignored() {
    let properties = said(
        "/p/a.rs",
        &[(
            "/p",
            "[*]\nINDENT_STYLE = Tab\nindent_size = TAB\ntab_width = eight\ninsert_final_newline = maybe\ntrim_trailing_whitespace = TRUE\n",
        )],
    );

    assert_eq!(properties.indent_style, Some(Style::Tab));
    assert_eq!(properties.indent_size, Some(IndentSize::Tab));
    assert_eq!(properties.tab_width, None);
    assert_eq!(properties.insert_final_newline, None);
    assert_eq!(properties.trim_trailing_whitespace, Some(true));
}

#[test]
fn comments_blank_lines_a_byte_order_mark_and_windows_line_endings_are_read() {
    let text = "\u{feff}# a comment\r\n; another\r\n\r\n[*]\r\nindent_style = tab ; not a comment, a bad value\r\ntab_width = 8\r\n";

    let properties = said("/p/a.c", &[("/p", text)]);

    assert_eq!(properties.tab_width, Some(8));
    assert_eq!(
        properties.indent_style, None,
        "a value that has more after it is not one of the values"
    );
}

#[test]
fn the_columns_a_tab_and_a_level_are() {
    let tabs = said(
        "/p/a",
        &[(
            "/p",
            "[*]\nindent_style = tab\nindent_size = tab\ntab_width = 8\n",
        )],
    );
    assert_eq!(tabs.tab_columns(), Some(8));
    assert_eq!(tabs.level_columns(), Some(8));

    let spaces = said(
        "/p/a",
        &[("/p", "[*]\nindent_style = space\nindent_size = 2\n")],
    );
    assert_eq!(
        spaces.tab_columns(),
        Some(2),
        "tab_width follows indent_size"
    );
    assert_eq!(spaces.level_columns(), Some(2));

    assert_eq!(Properties::default().tab_columns(), None);
    assert!(!Properties::default().says_indentation());
    assert!(spaces.says_indentation());
}

#[test]
fn end_of_line_and_charset_are_kept_when_they_are_values_of_the_specification() {
    let properties = said(
        "/p/a",
        &[("/p", "[*]\nend_of_line = CRLF\ncharset = utf-8-bom\n")],
    );
    assert_eq!(properties.end_of_line.as_deref(), Some("crlf"));
    assert_eq!(properties.charset.as_deref(), Some("utf-8-bom"));

    let bad = said(
        "/p/a",
        &[("/p", "[*]\nend_of_line = windows\ncharset = ebcdic\n")],
    );
    assert_eq!(bad.end_of_line, None);
    assert_eq!(bad.charset, None);
}

#[test]
fn files_are_found_above_the_file_and_root_true_stops_the_search() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path();
    let nested = top.join("a/b");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        top.join(".editorconfig"),
        "[*]\nindent_size = 8\ntab_width = 3\n",
    )
    .unwrap();
    fs::write(
        top.join("a/.editorconfig"),
        "root = true\n[*.txt]\nindent_style = tab\n",
    )
    .unwrap();
    fs::write(
        nested.join(".editorconfig"),
        "[*.txt]\ntrim_trailing_whitespace = true\n",
    )
    .unwrap();

    let properties = Properties::for_file(&nested.join("f.txt"));

    assert_eq!(
        properties.indent_style,
        Some(Style::Tab),
        "from a/, which is a root"
    );
    assert_eq!(properties.trim_trailing_whitespace, Some(true), "from a/b/");
    assert_eq!(
        properties.indent_size, None,
        "the file above the root is not read"
    );
    assert_eq!(properties.tab_width, None);
}
